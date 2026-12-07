# WP-301: Pay schedules and pay periods (PRL-1)

Read `../v0.3-v0.5-design.md` first. Migration **0021**.

## Files you own
- `crates/core/src/pay_periods.rs`, `crates/store/src/pay_periods.rs`, `crates/api/src/routes/pay_periods.rs`,
  `crates/store/migrations/0021_pay_periods.sql`

## Model
```rust
pub enum Frequency { Weekly, Biweekly, SemiMonthly, Monthly }
pub struct PaySchedule { id, organization_id, legal_employer_id: Uuid, name: String, frequency,
    anchor_start: NaiveDate /* first day of some real period; weekly/biweekly repeat from here */,
    pay_day_offset_days: i32 /* pay date = period end + offset, 0..=31 */, active: bool, created_at, updated_at }
pub enum PeriodStatus { Open, Closed }   // Closed when a pay run locks it (WP-404)
pub struct PayPeriod { id, organization_id, schedule_id, start_date, end_date, pay_date, status, created_at }
/// Pure: the period containing `d`.
pub fn period_containing(f: Frequency, anchor: NaiveDate, d: NaiveDate) -> (NaiveDate, NaiveDate)
/// Pure: the next `n` periods starting with the one containing `from`.
pub fn periods_from(f: Frequency, anchor: NaiveDate, from: NaiveDate, n: usize) -> Vec<(NaiveDate, NaiveDate)>
```
Semi-monthly: 1st–15th and 16th–end of month (anchor ignored). Monthly: calendar month (anchor ignored).
Weekly/biweekly: 7/14-day blocks aligned to `anchor_start` (works before the anchor too).
Tables: `pay_schedules`, `pay_periods` (UNIQUE(schedule_id, start_date)). FK to legal_employers ok.

## Store (read `PayRead`, write `PayManage`)
create/get/list/update schedule (name 1..=100, offset 0..=31; legal employer must exist and be active);
`ensure_periods(store, actor, schedule_id, through: NaiveDate) -> Vec<PayPeriod>` creates missing periods from the
period containing today−31 days through `through` (idempotent); `list_periods(schedule_id, from, to)`;
`period_for(store, actor, schedule_id, date) -> PayPeriod` (creates if missing);
`set_period_status(tx, period_id, status)` (pub, for WP-404). Emit `pay_period.created` for each new period.
Self: a worker may read the schedules and periods of their legal employer (for timesheets).

## API
`GET/POST /pay-schedules` · `GET/PATCH /pay-schedules/{id}` · `POST /pay-schedules/{id}/periods {"through"}` ·
`GET /pay-schedules/{id}/periods?from&to` · `GET /pay-periods/{id}`.

## Tests
Pure: weekly/biweekly alignment incl. dates before anchor; semi-monthly Feb (16–28/29); monthly; periods_from.
Store: ensure_periods idempotent; pay_date = end + offset; inactive employer → 422; permissions; other org.
API: each route once.

## Done when
`cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings` pass.
