# WP-306: Timesheets per pay period (TIME-4, TIME-5)

Read `../v0.3-v0.5-design.md`, `WP-301-pay-periods.md`, `WP-305-time-entries.md` (both merged). Migration **0025**.

## Files you own
- `crates/core/src/timesheets.rs`, `crates/store/src/timesheets.rs`, `crates/api/src/routes/timesheets.rs`,
  `crates/store/migrations/0025_timesheets.sql`

## Model
```rust
pub enum TimesheetStatus { Draft, Submitted, Approved, Locked }
pub struct Timesheet { id, organization_id, worker_id, pay_period_id, status, submitted_at, approved_by, approved_at,
    locked_at, comments: Vec<Comment> /* JSON: author, text, at */, created_at, updated_at }
pub struct TimesheetView { timesheet: Timesheet, period: PayPeriod, entries: Vec<EntryView /* from WP-305 list */>,
    days: Vec<(NaiveDate, Minutes)>, total: Minutes, weeks: Vec<(NaiveDate /*week start*/, Minutes)>, exceptions: usize }
```
UNIQUE(worker_id, pay_period_id). The worker's pay schedule: the active schedule of their legal employer (first by name;
422 if none).
- `get_or_create(worker_id, period_id)` (TimeRead or self); `current_for_me()` uses the period containing today.
- `submit` (self human, or TimeManage): draft → submitted; open entries (no clock_out) → 422. Notify managers.
- `approve` (TimeManage; managers only for workers whose manager chain includes them — v0.3: any TimeManage holder,
  scoping arrives with WP-509), `reject` (→ draft, comment required), `bulk_approve(ids)` (each independently; report
  per id).
- `lock_in_tx(tx, ids)` pub for WP-404: approved → locked, and lock the entries via
  `time_entries::set_locked_in_tx`. Unlock is not supported in v0.3 (corrections become retro adjustments, WP-404).
- `comment(id, text)`. `list(period_id?, status?, worker_id?)`.
Emit `timesheet.submitted`, `timesheet.approved`.

## API
`GET /timesheets?period_id&status&worker_id` · `GET /workers/{id}/timesheets/{period_id}` · `GET /me/timesheet` ·
`POST /timesheets/{id}/submit|approve|reject|comment` · `POST /timesheets/bulk-approve {"ids"}`.

## Tests
totals by day and week across a period boundary; submit with open entry → 422; approve → reject needs comment; bulk
approve reports failures; lock locks entries; self vs others.

## Done when
`cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings` pass.
