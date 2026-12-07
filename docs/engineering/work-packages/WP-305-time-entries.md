# WP-305: Time clock and time entries (TIME-1, 2, 3, 6)

Read `../v0.3-v0.5-design.md` first. Migration **0024**.

## Files you own
- `crates/core/src/time_entries.rs`, `crates/store/src/time_entries.rs`, `crates/api/src/routes/time_entries.rs`,
  `crates/store/migrations/0024_time_entries.sql`

## Model
```rust
pub enum EntrySource { Clock, Manual, Import }
pub struct Break { pub start: DateTime<Utc>, pub end: Option<DateTime<Utc>>, pub paid: bool }
pub struct TimeEntry { id, organization_id, worker_id, role_id: Uuid, location_id: Option<Uuid>, shift_id: Option<Uuid>,
    clock_in: DateTime<Utc>, clock_out: Option<DateTime<Utc>>, breaks: Vec<Break> /* JSON column */, source,
    notes: Option<String>, work_date: NaiveDate /* local date of clock_in at the location (or worker home location) tz */,
    locked: bool, voided: bool, created_by, created_at, updated_at }
pub struct EntryRevision { id, entry_id, changed_by, reason: String, before: TimeEntry, after: TimeEntry, at }
pub enum Exception { MissedPunch, Overlap, LongShift /* > 16h */, FarFromSchedule /* > 30 min from shift start/end */, Unscheduled }
/// Paid minutes: (clock_out − clock_in) − unpaid breaks. Open entries → None.
pub fn worked_minutes(e: &TimeEntry) -> Option<Minutes>
pub fn exceptions(e: &TimeEntry, others: &[TimeEntry], shift: Option<(DateTime<Utc>, DateTime<Utc>)>, now: DateTime<Utc>) -> Vec<Exception>
```
MissedPunch: open for more than 16h. `shift_id` is a plain id (shifts belong to WP-302: if the `shifts` table query
fails or finds nothing, treat as no shift).

## Store
- Self (human or agent? **human only**): `clock_in(role_id, shift_id?, location_id?)` (Conflict if an open entry exists),
  `start_break(paid)`, `end_break`, `clock_out` (closes an open break). Role must be one of the worker's current
  agreement roles (`hrms_store::agreements::current_agreement` lines' role_ids) or any role if the agreement has a
  default line; otherwise 422 on `role_id`.
- `TimeManage`: `create_entry` (manual, with reason), `update_entry(id, patch, reason)` (reason 1..=500 required;
  writes an `EntryRevision`; never edits a `locked` entry → Conflict), `void_entry(id, reason)`.
- Self may create manual entries and edit their own **unlocked** entries too, also with a reason (TIME-3).
- Read: `TimeRead` or self. `list_entries(worker_id?, from, to)` with `exceptions` computed per entry (response
  `{entry, worked_minutes, exceptions}`); `entry_history(id)` → revisions.
- `pub async fn set_locked_in_tx(tx, org, entry_ids, locked)` for WP-306.
Emit `time_entry.created`, `time_entry.updated`. Tables: `time_entries`, `time_entry_revisions`.

## API
`POST /me/clock/in|out` · `POST /me/clock/break/start|end` · `GET /me/clock` (open entry or null) · `GET/POST /time-entries` ·
`GET/PATCH /time-entries/{id}` · `POST /time-entries/{id}/void` · `GET /time-entries/{id}/history`.

## Tests
worked_minutes with paid/unpaid breaks; exceptions table; clock in twice → 409; clock out closes break; edit without
reason → 422; revision kept; locked → 409; role not in agreement → 422; agent token clock → 403; permissions.

## Done when
`cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings` pass.
