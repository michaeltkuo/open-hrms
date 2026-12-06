# WP-302: Events, shifts and assignments (SCH-1, 2, 3, 9, 10)

Read `../v0.3-v0.5-design.md` first. Migration **0022**. The shift board (WP-303) and conflict checks (WP-304)
build on this; keep the pub fns below stable.

## Files you own
- `crates/core/src/scheduling.rs`, `crates/store/src/scheduling.rs`, `crates/api/src/routes/scheduling.rs`,
  `crates/store/migrations/0022_scheduling.sql`

## Model
```rust
pub struct Event { id, organization_id, name, location_id: Option<Uuid>, starts_on: NaiveDate, ends_on: NaiveDate,
    notes: Option<String>, custom_fields: Map<String, Value>, status: EventStatus /* draft|confirmed|cancelled */, created_at, updated_at }
pub enum FillMethod { Assign, Claim, Request }
pub enum ShiftStatus { Draft, Published, Cancelled }
pub struct Shift { id, organization_id, event_id: Option<Uuid>, location_id: Uuid, role_id: Uuid,
    starts_at: DateTime<Utc>, ends_at: DateTime<Utc>, unpaid_break_minutes: i64, headcount: i32, fill_method: FillMethod,
    pay_override: Option<PayLineInput> /* hrms_core::agreements */, notes: Option<String>, status: ShiftStatus,
    published_at: Option<DateTime<Utc>>, created_at, updated_at }
pub enum AssignmentStatus { Assigned, Offered /* contractor gig offer, WP-303 */, Declined, Dropped, Removed }
pub struct Assignment { id, organization_id, shift_id, worker_id, status, assigned_by: Uuid, created_at, updated_at }
pub struct ShiftView { #[serde(flatten)] shift: Shift, assigned: Vec<Assignment /* status assigned */>, open_slots: i32 }
```
Rules: event name 1..=200, ends_on ≥ starts_on, ≤ 31 days. Shift: ends_at > starts_at, length ≤ 24h, break 0..=240
and < length, headcount 1..=100, role and location exist and are active (FK ok), event exists if set.
Tables: `events`, `shifts`, `shift_assignments` (UNIQUE(shift_id, worker_id)). Org default fill method: column
`default_fill_method` is not added; default is `assign` when absent from the input.

## Store
Read `SchedulesRead`; write `SchedulesWrite`.
- events: create/get/list(from,to)/update/cancel (cancel cancels its shifts and notifies assigned workers).
- shifts: create (draft), get, `list_shifts(filter: ShiftFilter { from, to, location_id, event_id, role_id, worker_id, status })`
  → Vec<ShiftView>, update (published shifts: re-notify assigned workers "Shift changed"), publish (many ids at once:
  `publish_shifts(ids)`, notify every assigned worker's user, emit `shift.published`), cancel.
- assignments: `assign(shift_id, worker_id)` — worker must be active/onboarding, not terminated; open slot needed
  (else Conflict "shift is full"); notify the worker if the shift is published; emit `shift.assigned`.
  `unassign(shift_id, worker_id)` → status removed.
  `pub async fn assign_in_tx(tx, actor, shift_id, worker_id, status: AssignmentStatus) -> Result<Assignment>` for WP-303.
  `pub async fn load_shift(tx_or_conn, org, id) -> Result<Shift>` for WP-303/304.
- Self: a worker lists their own shifts (`GET /me/shifts?from&to`): published shifts where they are assigned.
Conflict checks are WP-304's; call nothing for them here (WP-304 adds the call).

## API
`GET/POST /events` · `GET/PATCH /events/{id}` · `POST /events/{id}/cancel` · `GET/POST /shifts` ·
`GET/PATCH /shifts/{id}` · `POST /shifts/publish {"ids": [...]}` · `POST /shifts/{id}/cancel` ·
`POST /shifts/{id}/assign {"worker_id"}` · `POST /shifts/{id}/unassign {"worker_id"}` · `GET /me/shifts`.

## Tests
Validation table; create→assign→publish notifies; full shift → 409; terminated worker → 422; cancel event cancels
shifts; worker sees only their published shifts; list filters; permissions; other org.

## Done when
`cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings` pass.
