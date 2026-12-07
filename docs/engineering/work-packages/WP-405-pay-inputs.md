# WP-405: Pay inputs: commission sales, unit counts, extras

Read `../v0.3-v0.5-design.md` first. Migration **0029**. Pay runs (WP-404) read approved inputs for a period.

## Files you own
- `crates/core/src/pay_inputs.rs`, `crates/store/src/pay_inputs.rs`, `crates/api/src/routes/pay_inputs.rs`,
  `crates/store/migrations/0029_pay_inputs.sql`

## Model
```rust
pub enum InputKind {
    CommissionSale { basis: CommissionBase /* booked|collected, from hrms_core::agreements */, revenue: Cents, reference: String /* invoice / booking id */ },
    Units { role_id: Option<Uuid>, quantity: i64, unit_label: String },
    Bonus { discretionary: bool },          // amount in `amount`
    Reimbursement { category: String },     // mileage, travel, per diem, other; amount in `amount`
    Adjustment,                             // +/− amount, note required
}
pub struct PayInput { id, organization_id, worker_id, date: NaiveDate, kind: InputKind /* JSON, tagged "type" */,
    amount: Option<Cents>, note: Option<String>, status: Status /* submitted|approved|rejected|included */,
    pay_run_id: Option<Uuid>, created_by, decided_by, decided_at, created_at, updated_at }
```
Rules: revenue 1..=10_000_000_000 cents; quantity 1..=1_000_000; amount required for Bonus/Reimbursement/Adjustment
(Adjustment may be negative, ≥ −100_000_000), absent for CommissionSale/Units (pay runs compute them from the
agreement). Note required for Adjustment and discretionary Bonus. Units allowed for the worker (any type);
CommissionSale only if the worker's current agreement has a commission line (check via
`hrms_store::agreements::current_agreement`).
Store: create (`PayManage` or self human for Units/Reimbursement — submitted), approve/reject (`PayManage`), list(worker,
period from/to, status), `pub async fn approved_for_period(store, org, worker_id, from, to) -> Vec<PayInput>` and
`pub async fn mark_included_in_tx(tx, ids, pay_run_id)` for WP-404. Edit only while submitted. Emit `pay_input.approved`.
Commission on `collected` basis: date = payment date; on `booked`: booking date (document it).

## API
`GET/POST /pay-inputs` · `PATCH /pay-inputs/{id}` · `POST /pay-inputs/{id}/approve|reject` · `GET/POST /me/pay-inputs`.

## Tests
validation table; commission without commission line → 422; self units submit, approve; edit after approve → 409;
approved_for_period filters dates/status.

## Done when
`cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings` pass.
