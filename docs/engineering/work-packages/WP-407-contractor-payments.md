# WP-407: Contractor payments (PRL-5)

Read `../v0.3-v0.5-design.md` first. Migration **0032**.

## Files you own
- `crates/core/src/contractor_payments.rs`, `crates/store/src/contractor_payments.rs`,
  `crates/api/src/routes/contractor_payments.rs`, `crates/store/migrations/0032_contractor_payments.sql`

## Model
```rust
pub enum Method { Ach, Check, Card, Cash, Other }
pub struct ContractorPayment { id, organization_id, worker_id, legal_employer_id /* paying entity */, paid_on: NaiveDate,
    amount: Cents, method, reference: Option<String>, memo: Option<String>, work_log_ids: Vec<Uuid>, event_ids: Vec<Uuid>,
    reportable_1099: bool /* default true; false for reimbursements, card payments (reported on 1099-K) */, voided: bool,
    void_reason, created_by, created_at, updated_at }
```
Rules: worker must be a contractor; amount 1..=100_000_000; `method == Card` forces `reportable_1099 = false` (note:
card/third-party network payments are reported by the processor on 1099-K); paid_on not more than 7 days in the future.
On create with `work_log_ids`: those logs must be the worker's and `approved`; mark them paid via
`hrms_store::work_logs::mark_paid_in_tx` (WP-308; if that fn doesn't exist yet in your base, update `work_logs` with SQL:
`UPDATE work_logs SET status='paid', payment_id=? WHERE id=? AND status='approved'` and leave a `// TODO(WP-308)`).
`PayManage` write; `PayRead` read; self reads own. Void (reason required) un-marks nothing (document: logs stay paid).
`pub async fn totals_by_worker(store, org, legal_employer_id, year) -> Vec<(worker_id, Cents /*reportable*/, Cents /*all*/)>` for WP-408.
Emit `contractor_payment.recorded`.

## API
`GET/POST /contractor-payments` (filters worker_id, from, to) · `GET /contractor-payments/{id}` ·
`POST /contractor-payments/{id}/void` · `GET /me/payments`.

## Tests
employee → 422; card not reportable; work logs must be approved; totals exclude voided and non-reportable; self.

## Done when
`cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings` pass.
