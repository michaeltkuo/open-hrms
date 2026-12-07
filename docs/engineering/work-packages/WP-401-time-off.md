# WP-401: Time off: types, policies, holidays, balances, accrual (PTO-1, 2, 4)

Read `../v0.3-v0.5-design.md` first. Migration **0027**. Requests and approvals are WP-402 (it calls your ledger fns).

## Files you own
- `crates/core/src/time_off.rs`, `crates/store/src/time_off.rs`, `crates/api/src/routes/time_off.rs`,
  `crates/store/migrations/0027_time_off.sql`

## Model
```rust
pub struct TimeOffType { id, organization_id, name, code /* unique, e.g. VAC */, paid: bool, tracks_balance: bool, active, created_at, updated_at }
pub enum AccrualMethod { PerHourWorked { minutes_per_hour_worked: i64 /* e.g. 1 hour per 30 worked = 2 */ }, PerPayPeriod { minutes: i64 }, AnnualGrant { minutes: i64, grant_month: u32, grant_day: u32 }, None }
pub struct TimeOffPolicy { id, organization_id, type_id, name, worker_types: Vec<WorkerType>, location_ids: Vec<Uuid> /* empty = all */,
    accrual: AccrualMethod, cap_minutes: Option<i64>, carryover_minutes: Option<i64> /* at year end; None = unlimited */,
    waiting_days: i32, active, created_at, updated_at }
pub struct Holiday { id, organization_id, legal_employer_id: Option<Uuid> /* None = all */, date: NaiveDate, name, paid: bool }
pub enum LedgerKind { Accrual, Grant, Used, Adjustment, Carryover, Expired }
pub struct LedgerEntry { id, organization_id, worker_id, type_id, date, minutes: i64 /* + adds, − uses */, kind, reference: Option<String>, note: Option<String>, created_by, created_at }
/// Pure accrual: minutes earned for `worked` minutes, applying cap against `balance`.
pub fn accrue_for_hours(method: &AccrualMethod, worked: Minutes, balance: i64, cap: Option<i64>) -> i64
pub fn year_end_carryover(balance: i64, carryover: Option<i64>) -> i64   // minutes expired (≥ 0)
pub fn us_federal_holidays(year: i32) -> Vec<(NaiveDate, &'static str)>   // 11 holidays incl. Juneteenth; observed dates (Sat→Fri, Sun→Mon)
```
`policies_for(worker)`: active policies whose worker_types contain the worker's type and whose location_ids are empty
or contain the home location; `waiting_days` after start_date before accrual starts.

## Store
`TimeOffConfigure`: types, policies, holidays CRUD; `install_federal_holidays(year, legal_employer_id?)`;
`adjust_balance(worker_id, type_id, minutes, note)` (note required). Read balances: `TimeOffApprove`, `PayRead`, or self.
- `balance(worker_id, type_id, on: NaiveDate) -> i64` = Σ ledger minutes with date ≤ on.
- `balances(worker_id, on) -> Vec<{type, balance_minutes}>`.
- pub for other WPs: `record_usage_in_tx(tx, actor, worker_id, type_id, date, minutes, reference)` (WP-402),
  `accrue_for_period_in_tx(tx, actor, worker_id, period_end, worked: Minutes) -> Vec<LedgerEntry>` (WP-404 calls it at
  lock), `run_annual_grants(store, org, today) -> usize` and `run_year_end(store, org, year) -> usize` (orchestrator
  wires into the daily loop).
Emit `time_off.balance_adjusted`.

## API
`GET/POST /time-off/types` · `PATCH /time-off/types/{id}` · `GET/POST /time-off/policies` · `PATCH /time-off/policies/{id}` ·
`GET/POST /holidays` · `POST /holidays/federal {"year","legal_employer_id"}` · `GET /workers/{id}/time-off/balances?on=` ·
`GET /workers/{id}/time-off/ledger?type_id` · `POST /workers/{id}/time-off/adjust` · `GET /me/time-off/balances`.

## Tests
accrual table (per hour worked 1/30 → 40h = 80 min; cap); carryover expiry; federal holidays 2026 (July 4 is Saturday →
observed Fri July 3; Juneteenth Fri June 19); install idempotent; adjust needs note; self reads own balances; other org.

## Done when
`cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings` pass.
