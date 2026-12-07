# WP-402: Time-off requests and approvals (PTO-3)

Read `../v0.3-v0.5-design.md` and `WP-401-time-off.md` (merged). Migration **0028**.

## Files you own
- `crates/core/src/time_off_requests.rs`, `crates/store/src/time_off_requests.rs`,
  `crates/api/src/routes/time_off_requests.rs`, `crates/store/migrations/0028_time_off_requests.sql`

## Model
```rust
pub enum RequestStatus { Pending, Approved, Denied, Cancelled }
pub struct DayPart { pub date: NaiveDate, pub minutes: i64 /* 1..=1440 */ }
pub struct TimeOffRequest { id, organization_id, worker_id, type_id, days: Vec<DayPart> /* JSON */, total_minutes: i64,
    note: Option<String>, status, decided_by, decided_at, decision_note, created_at, updated_at }
```
Table name **`time_off_requests`** (WP-304 and WP-505 query it by that name: columns `worker_id`, `status`, and
`start_date`/`end_date` — store the first and last day as columns too).
Rules: 1..=60 days, dates unique and sorted, no holiday dates of the worker's legal employer (skip them with a note in
the response), type active; balance check for `tracks_balance` types: `time_off::balance(on = last day)` −
pending/approved future requests ≥ total → else 422 "not enough balance" (owners may override with `allow_negative`
when approving). Create: self (human or agent of self) or `TimeOffApprove` on behalf. Approve (`TimeOffApprove`):
writes usage via `time_off::record_usage_in_tx` per day (reference = request id), notifies the worker, emit
`time_off.approved`. Deny (note required). Cancel: worker while pending; approver after approval (reverses usage with
positive `Adjustment` ledger entries). `calendar(from, to, location_id?)` → approved/pending requests for a team view
(`TimeOffApprove` or `SchedulesRead`). `pub async fn approved_minutes_in_range(store, org, worker_id, from, to) -> Vec<(NaiveDate, type_id, minutes, paid)>` for pay runs.

## API
`GET/POST /time-off/requests` · `GET /time-off/requests/{id}` · `POST /time-off/requests/{id}/approve|deny|cancel` ·
`GET /time-off/calendar?from&to` · `GET/POST /me/time-off/requests`.

## Tests
balance check incl. pending; holiday skipped; approve writes ledger; cancel after approve restores; deny needs note;
calendar; permissions; other org.

## Done when
`cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings` pass.
