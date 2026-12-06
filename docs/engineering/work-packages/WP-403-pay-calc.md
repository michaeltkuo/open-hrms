# WP-403: Pay calculation engine (pure) (PRL-2, PRL-3)

Read `../v0.3-v0.5-design.md`, `WP-307-overtime.md` and `crates/core/src/agreements.rs` (merged). No database.

## Files you own
- `crates/core/src/pay_calc.rs`

## Input → output
```rust
pub enum EarningType { Regular, Overtime, PerEvent, PerShift, Daily, Salary, ProjectFee, PerUnit, Commission, Bonus,
    Reimbursement, TimeOffPaid, Holiday, Adjustment, MinimumWageMakeUp, Retro }
pub struct PayLineOut { pub earning: EarningType, pub role_id: Option<Uuid>, pub minutes: Option<Minutes>, pub quantity: Option<i64>,
    pub rate: Option<Cents>, pub amount: Cents, pub explanation: String, pub source_ids: Vec<Uuid> }
pub struct WorkedShift { pub id: Uuid, pub date: NaiveDate, pub role_id: Uuid, pub minutes: Minutes, pub pay_override: Option<PayLineInput> }
pub struct CalcInput {
    pub worker_type: WorkerType, pub flsa: Option<FlsaStatus>, pub state: String,
    pub period: (NaiveDate, NaiveDate), pub agreement_lines: Vec<PayLineInput>,   // current agreement on period end
    pub worked: Vec<WorkedShift>,              // approved time (employees), grouped per entry
    pub work_logs: Vec<(Uuid, NaiveDate, Option<Uuid> /*role*/, Option<i64> /*qty*/, Option<Minutes>, Option<Cents>)>, // contractors
    pub inputs: Vec<(Uuid, NaiveDate, InputKind /*pay_inputs*/, Option<Cents>)>,
    pub time_off: Vec<(NaiveDate, Minutes, bool /*paid*/)>, pub holidays: Vec<(NaiveDate, bool /*paid*/)>,
    pub periods_per_year: u32,                 // for salary: 52, 26, 24, 12
    pub prior_weeks: Vec<WeekResult>,          // overtime already computed for weeks that started in the previous period
}
pub struct CalcResult { pub lines: Vec<PayLineOut>, pub gross: Cents, pub weeks: Vec<WeekResult>, pub warnings: Vec<String> }
pub fn calculate(input: &CalcInput) -> CalcResult
```
Rules (each line's `explanation` shows the arithmetic, e.g. "12h 30m × $25.00/h = $312.50"):
1. Each worked item: pay line by `agreements::resolve_pay_line(lines, Some(role))`, shift `pay_override` wins (PRD
   "Pay resolution"). Hourly → Regular (rate × minutes/60). PerShift → PerShift flat per worked item. PerEvent → one per
   distinct (date, role) item. Daily → one per distinct date. No line → warning "no pay line for role", amount 0.
2. Salary: `amount / periods_per_year` once per period (Salary). Exempt salaried employees: no overtime.
3. Overtime (non-exempt employees): build `overtime::WorkItem`s from rule 1 (Hourly → Hourly{rate}, flat lines →
   Flat{amount}, plus non-discretionary bonuses and commissions dated in the week), `compute_weeks` with threshold
   `rules::overtime_weekly_hours(state)` × 60. Only weeks whose **last day** falls in the period are paid in this period
   (a week spanning two periods is paid in the later one; `prior_weeks` is informational). Overtime line per week.
4. Minimum wage: for employees, per week `minimum_wage_shortfall(week, rules::minimum_wage(state, week end).cents)` > 0
   → MinimumWageMakeUp line.
5. Contractors: work logs → PerUnit (qty × line amount, unit label in the explanation), hourly minutes, flat `amount`,
   else per_event/project_fee line amount once per log. No overtime, no minimum wage.
6. Inputs: CommissionSale → revenue × bps / 10000 (round half up) on the commission line (basis must match, else warning
   and skipped); then `draw`: if Σ commission in the period < draw, add an Adjustment line for the difference marked
   "draw" (non-recoverable in v0.4; say so). Units → PerUnit via the per_unit line for that role. Bonus, Reimbursement,
   Adjustment → as given (reimbursements are not wages; keep them out of overtime).
7. Paid time off and paid holidays (employees): minutes × hourly rate of the default (or first hourly) line → TimeOffPaid
   / Holiday; salaried → 0 (already in salary). Not hours worked for overtime.
`gross` = Σ lines. Deterministic order: by date, then earning type.

## Tests (table-driven worked examples)
hourly week with OT; two roles OT (weighted rate); per-event employee with OT; exempt salary biweekly (52000 × 100 / 26);
contractor per_unit 1200 images × $0.50 = $600; commission 10% of $12,000 collected with $1,500 draw → $1,200 +
$300 draw make-up; minimum wage make-up for a per-event employee; PTO 8h at $20; week spanning periods paid in the
later period; reimbursement excluded from OT.

## Done when
`cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings` pass.
