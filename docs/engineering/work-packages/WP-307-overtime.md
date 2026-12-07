# WP-307: Overtime and regular-rate engine (pure)

Read `../v0.3-v0.5-design.md` first. PRD TIME-7, TIME-8. Pure functions in `hrms-core`, no database. Pay runs
(WP-403/404) call this.

## Files you own
- `crates/core/src/overtime.rs`

## Background (FLSA, 29 CFR 778)
- Non-exempt employees get overtime for hours over 40 in a **workweek** (`hrms_core::time::workweek`). Florida and
  Georgia add nothing (`hrms_core::rules::overtime_weekly_hours(state)` gives the threshold; use it).
- The **regular rate** is all straight-time pay for the week (hourly pay at each rate, per-event / per-shift / daily /
  piece pay, non-discretionary bonuses and commissions) ÷ all hours worked that week.
- Straight-time pay already covers every hour, so the overtime **premium** is `0.5 × regular rate × overtime hours`.
  For one hourly rate r: 40·r + OT·1.5·r. Same result.
- Exempt employees and contractors get no overtime.

## Types and functions
```rust
pub enum WorkPay { Hourly { rate: Cents }, Flat { amount: Cents } }   // Flat = per event/shift/day/unit/commission piece
pub struct WorkItem { pub date: NaiveDate, pub minutes: Minutes, pub pay: WorkPay, pub label: String }
pub struct WeekInput { pub week_start: NaiveDate, pub items: Vec<WorkItem>, pub bonuses: Cents /* non-discretionary, already allocated to this week */,
    pub threshold_minutes: Minutes /* 40h = 2400 */, pub overtime_eligible: bool }
pub struct WeekResult {
    pub week_start: NaiveDate, pub total_minutes: Minutes, pub regular_minutes: Minutes, pub overtime_minutes: Minutes,
    pub straight_time: Cents,            // Σ hourly (rate × minutes / 60, rounded per item) + Σ flat + bonuses
    pub regular_rate_per_hour: Cents,    // straight_time × 60 / total_minutes, rounded (display; 0 if no minutes)
    pub overtime_premium: Cents,         // straight_time × overtime_minutes / (2 × total_minutes), rounded once
    pub explanation: Vec<String>,        // human-readable lines, e.g. "Regular rate: $1,040.00 ÷ 45h 00m = $23.11/h"
}
pub fn compute_week(input: &WeekInput) -> WeekResult
/// Groups items by Sunday-start workweek, then `compute_week` each (bonuses: pass a map week_start → Cents).
pub fn compute_weeks(items: Vec<WorkItem>, bonuses: &BTreeMap<NaiveDate, Cents>, threshold: Minutes, eligible: bool) -> Vec<WeekResult>
/// FLSA minimum-wage check for a week: if straight_time < min_rate × total_hours, the shortfall in cents (else 0).
pub fn minimum_wage_shortfall(week: &WeekResult, min_rate_per_hour: Cents) -> Cents
pub fn format_cents(c: Cents) -> String      // "$1,040.00", negative "-$5.00"
pub fn format_minutes(m: Minutes) -> String  // "45h 00m"
```
Arithmetic: all in `i128`, round half away from zero, only at the points named above. Hourly item pay =
`round(rate × minutes / 60)`. `overtime_minutes = max(0, total − threshold)` when eligible, else 0.

## Tests (table-driven, minimum)
1. 40h at $20 → no OT, straight 80000. 2. 45h at $20 → premium 5000 (total $950.00). 3. Two rates: 30h at $20 + 15h
at $30 → straight $1,050.00, regular rate $23.33, premium round(105000×300/(2×2700)) = 5833. 4. Per-event: 3 events
at $200 flat, 46h → straight $600, premium round(60000×360/(2×2760)) = 3913. 5. Bonus $100 with 50h at $15 → straight
$850, premium 8500. 6. Exempt → 0 premium. 7. Items across two weeks split correctly (Sat vs Sun). 8. Min-wage
shortfall: $500 flat for 50h at $7.25 min → shortfall 36250−50000 < 0 → 0; $300 flat for 50h → 6250.
9. format helpers.

## Done when
`cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings` pass.
