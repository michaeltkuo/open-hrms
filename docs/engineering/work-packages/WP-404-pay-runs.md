# WP-404: Pay runs: build, review, lock, retro (PRL-2, PRL-3, PRL-8)

Read `../v0.3-v0.5-design.md`, `WP-403-pay-calc.md`, and the merged store modules it reads. Migration **0030**.

## Files you own
- `crates/core/src/pay_runs.rs`, `crates/store/src/pay_runs.rs`, `crates/api/src/routes/pay_runs.rs`,
  `crates/store/migrations/0030_pay_runs.sql`

## Model
```rust
pub enum PayRunStatus { Draft, Review, Locked, Exported }
pub struct PayRun { id, organization_id, pay_period_id, legal_employer_id, status, gross_total: Cents, worker_count: i32,
    created_by, locked_by, locked_at, notes, created_at, updated_at }
pub struct PayRunWorker { id, pay_run_id, worker_id, worker_type, gross: Cents, warnings: Vec<String>, weeks: Vec<WeekResult> /*JSON*/ }
pub struct PayRunLine { id, pay_run_id, worker_id, position, #[serde(flatten)] line: PayLineOut /* lines stored as columns or JSON */ }
```
## Store (`PayManage` write, `PayRead` read; worker reads own lines once locked)
- `create(period_id)`: one per (period, legal employer) not voided (Conflict). Status draft.
- `build(id)` (draft/review): for every worker of that legal employer active at any time in the period (or with approved
  inputs/logs in it): gather approved **timesheets** for the period (`timesheets`, entries' worked minutes per role and
  shift), approved **work logs** (`work_logs`, by work_date in range, not paid), approved **pay inputs**
  (`pay_inputs::approved_for_period`), approved **time off** (`time_off_requests::approved_minutes_in_range`), holidays
  (`time_off`), the agreement on period end; call `pay_calc::calculate`; replace this run's worker rows and lines.
  Status → review. Missing timesheets (employee active in period with no approved timesheet) → warning on that worker.
- `lock(id)`: review → locked in one tx: lock timesheets (`timesheets::lock_in_tx`), mark inputs included, set the
  pay period closed (`pay_periods::set_period_status_in_tx` or SQL), accrue time off for hours worked
  (`time_off::accrue_for_period_in_tx`), emit `payrun.locked`, notify each worker with a user ("Pay summary ready").
- **Retro (PRL-8)**: `build` also compares, for each worker, the last 3 locked runs' lines against a recalculation with
  the agreement versions in force on those periods' dates *now* (new back-dated versions). A positive difference becomes
  one `Retro` line per prior period ("Rate change effective 2026-11-01: +$40.00 for period Nov 1–15"). Never negative
  in v0.4 (warning instead).
- `worker_detail(run_id, worker_id)`; `list(period?, status?)`; `GET /me/pay` → my locked runs' gross and lines.
- `mark_exported_in_tx(tx, id)` pub for WP-406.

## API
`GET/POST /pay-runs` · `GET /pay-runs/{id}` (with per-worker totals) · `POST /pay-runs/{id}/build|lock` ·
`GET /pay-runs/{id}/workers/{worker_id}` · `GET /me/pay`.

## Tests
end to end with fixtures through the real store fns: hourly employee with OT from timesheets, contractor with work
logs, commission input, PTO; lock closes period and locks timesheets; second create → 409; retro line after adding a
back-dated agreement version; worker sees own only after lock.

## Done when
`cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings` pass.

## Notes from merged work (read before starting)
- `pay_inputs::InputKind` (WP-405, stored form) and `pay_calc::InputKind` (WP-403, calculation form) are different types.
  Map one to the other in `pay_runs.rs`: CommissionSale{basis, revenue} → `pay_calc::InputKind::CommissionSale{base: basis, role_id: None}`
  with amount = revenue; Units{role_id, quantity} → Units{role_id, quantity}; Bonus{discretionary} → Bonus{non_discretionary: !discretionary};
  Reimbursement → Reimbursement; Adjustment → Adjustment.
- Lock time entries with `timesheets::lock_in_tx(tx, actor, ids)` (it takes the actor). Mark work logs paid with
  `work_logs::mark_paid_in_tx` only from contractor payments (WP-407), not from the pay run.
- Holidays are paid as an 8-hour day by the engine; time off comes from `time_off_requests::approved_minutes_in_range`.
- Call the store's transactional helpers on the same transaction; the in-memory test store has one connection, so calling a
  service that opens its own transaction while yours is open deadlocks.
