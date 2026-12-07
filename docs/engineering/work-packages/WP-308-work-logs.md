# WP-308: Contractor work logs (TIME-11)

Read `../v0.3-v0.5-design.md` first. Migration **0026**. Contractors are paid for completed gigs, units or optional
hours, recorded separately from employee time.

## Files you own
- `crates/core/src/work_logs.rs`, `crates/store/src/work_logs.rs`, `crates/api/src/routes/work_logs.rs`,
  `crates/store/migrations/0026_work_logs.sql`

## Model
```rust
pub enum WorkLogStatus { Submitted, Approved, Rejected, Paid }
pub struct WorkLog { id, organization_id, worker_id, work_date: NaiveDate, role_id: Option<Uuid>, shift_id: Option<Uuid>,
    event_id: Option<Uuid>, description: String, quantity: Option<i64> /* units for per_unit */, minutes: Option<Minutes>,
    amount: Option<Cents> /* flat amount when no agreement line applies */, status, submitted_by, decided_by, decided_at,
    decision_note, created_at, updated_at }
```
Rules: worker must be a contractor; description 1..=1000; at least one of quantity (1..=1_000_000), minutes
(1..=1440), amount (1..=100_000_000 cents); work_date not in the future. Edit/delete only while `submitted`.
`Paid` is set by contractor payments (WP-407) via `pub async fn mark_paid_in_tx(tx, org, ids, payment_id)`
(add a nullable `payment_id` column).
Read `TimeRead` or self; approve/reject `TimeManage` (reject note required); submit: self (human) or `TimeManage`.
`list_work_logs(worker_id?, status?, from, to)`. Emit `work_log.submitted`, `work_log.approved`.
Notify `TimeManage` holders on submit (kind "work_log").

## API
`GET/POST /work-logs` · `GET/PATCH /work-logs/{id}` · `POST /work-logs/{id}/approve|reject` · `GET /me/work-logs`.

## Tests
employee can't have work logs (422); future date 422; contractor submits, manager approves; reject needs note; edit
after approve → 409; self sees own only; mark_paid_in_tx.

## Done when
`cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings` pass.
