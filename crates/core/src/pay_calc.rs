//! Pay calculation engine (WP-403). See docs/engineering/v0.3-v0.5-design.md (module `pay_calc`).
//!
//! Pure: no I/O, no database. Given one worker's agreement, approved time and pay inputs for a pay period, it returns
//! the pay lines, gross pay and workweek results. Pay-line resolution comes from `agreements`; overtime and the regular
//! rate come from `overtime` (WP-307).
//!
//! Arithmetic is integer cents and minutes. Rounding is half away from zero, applied per line item as documented on
//! each rule.
use std::collections::BTreeMap;

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::agreements::{CommissionBase, PayBasis, PayLine, PayLineInput, resolve_pay_line};
use crate::money::Cents;
use crate::overtime::{self, WeekResult, WorkItem, WorkPay, format_cents, format_minutes};
use crate::rules;
use crate::time::{Minutes, workweek};
use crate::workers::{FlsaStatus, WorkerType};

/// Length of the paid holiday used when a holiday has no minutes of its own (8 hours).
const STANDARD_DAY: Minutes = Minutes(8 * 60);

/// What a pay line pays for. Declaration order breaks ties between lines on the same date.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EarningType {
    Regular,
    Overtime,
    PerEvent,
    PerShift,
    Daily,
    Salary,
    ProjectFee,
    PerUnit,
    Commission,
    Bonus,
    Reimbursement,
    TimeOffPaid,
    Holiday,
    Adjustment,
    MinimumWageMakeUp,
    Retro,
}

/// One pay line for the period. Explanations show the arithmetic.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PayLineOut {
    pub earning: EarningType,
    pub role_id: Option<Uuid>,
    pub minutes: Option<Minutes>,
    pub quantity: Option<i64>,
    /// Cents per hour for hourly-based lines, cents per unit for per-unit lines.
    pub rate: Option<Cents>,
    pub amount: Cents,
    pub explanation: String,
    pub source_ids: Vec<Uuid>,
}

/// One approved worked item (a shift, or an entry on a timesheet).
#[derive(Debug, Clone, PartialEq)]
pub struct WorkedShift {
    pub id: Uuid,
    pub date: NaiveDate,
    pub role_id: Uuid,
    pub minutes: Minutes,
    /// A per-shift pay override. When present it wins over the agreement's pay line for the role.
    pub pay_override: Option<PayLineInput>,
}

/// Kind of a pay input (commission sale, unit count, bonus, reimbursement, adjustment).
///
/// Defined here as a stand-in until the `pay_inputs` module (WP-405) exports its own type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputKind {
    /// A sale. The input's amount is the revenue on the sale's basis. `base` must match the commission line.
    CommissionSale {
        base: CommissionBase,
        role_id: Option<Uuid>,
    },
    /// A count of units for the per-unit line of `role_id`. The input's amount is not used.
    Units {
        role_id: Option<Uuid>,
        quantity: i64,
    },
    /// A bonus. Non-discretionary bonuses are included in the regular rate.
    Bonus { non_discretionary: bool },
    /// Expense reimbursement. Not wages, so never in the regular rate or overtime.
    Reimbursement,
    /// Any other adjustment, paid as given.
    Adjustment,
}

/// A contractor work log: `(id, date, role, quantity, minutes, flat amount)`.
pub type WorkLogRow = (
    Uuid,
    NaiveDate,
    Option<Uuid>,
    Option<i64>,
    Option<Minutes>,
    Option<Cents>,
);

/// A pay input: `(id, date, kind, amount)`.
pub type InputRow = (Uuid, NaiveDate, InputKind, Option<Cents>);

/// Everything the calculation needs for one worker and one pay period.
#[derive(Debug, Clone, PartialEq)]
pub struct CalcInput {
    pub worker_type: WorkerType,
    pub flsa: Option<FlsaStatus>,
    pub state: String,
    /// First and last day of the pay period, inclusive.
    pub period: (NaiveDate, NaiveDate),
    /// Pay lines of the agreement in force on the period end.
    pub agreement_lines: Vec<PayLineInput>,
    /// Approved time for employees.
    pub worked: Vec<WorkedShift>,
    /// Work logs for contractors.
    pub work_logs: Vec<WorkLogRow>,
    /// Commission sales, unit counts, bonuses, reimbursements and adjustments.
    pub inputs: Vec<InputRow>,
    /// Paid or unpaid time off: `(date, minutes, paid)`.
    pub time_off: Vec<(NaiveDate, Minutes, bool)>,
    /// Holidays: `(date, paid)`. A paid holiday is paid as one standard 8-hour day.
    pub holidays: Vec<(NaiveDate, bool)>,
    /// Pay periods per year, for salary: 52, 26, 24 or 12.
    pub periods_per_year: u32,
    /// Workweek results from the previous period. Only those that started in the previous period are used.
    pub prior_weeks: Vec<WeekResult>,
}

/// The result of one pay calculation.
#[derive(Debug, Clone, PartialEq)]
pub struct CalcResult {
    /// Pay lines, ordered by date then earning type.
    pub lines: Vec<PayLineOut>,
    /// Sum of all line amounts.
    pub gross: Cents,
    /// Workweek results for employees. Includes weeks that end after the period, so the caller can carry them forward.
    pub weeks: Vec<WeekResult>,
    /// Problems the admin should see. They never block the calculation.
    pub warnings: Vec<String>,
}

/// Computes the pay for one worker and pay period.
pub fn calculate(input: &CalcInput) -> CalcResult {
    let lines: Vec<PayLine> = input
        .agreement_lines
        .iter()
        .enumerate()
        .map(|(i, l)| to_line(i32::try_from(i).unwrap_or(i32::MAX), l))
        .collect();
    let mut calc = Calc {
        input,
        lines,
        entries: Vec::new(),
        warnings: Vec::new(),
    };

    let has_salary = calc.pay_salary();
    let mut bonuses: BTreeMap<NaiveDate, Cents> = BTreeMap::new();
    calc.pay_inputs(&mut bonuses);
    let weeks = match input.worker_type {
        WorkerType::Employee => {
            let items = calc.pay_shifts();
            calc.pay_time_off(has_salary);
            calc.pay_weeks(items, &bonuses, has_salary)
        }
        WorkerType::Contractor => {
            calc.pay_work_logs();
            Vec::new()
        }
    };

    let mut entries = calc.entries;
    entries.sort_by_key(|e| (e.date, e.line.earning));
    let gross = Cents(
        entries
            .iter()
            .fold(0i64, |acc, e| acc.saturating_add(e.line.amount.0)),
    );
    CalcResult {
        lines: entries.into_iter().map(|e| e.line).collect(),
        gross,
        weeks,
        warnings: calc.warnings,
    }
}

/// A pay line with the date it is paid for (used only for ordering).
struct Dated {
    date: NaiveDate,
    line: PayLineOut,
}

/// Worked items of one (date, role) or one date, paid once as a flat amount.
struct Group {
    role_id: Option<Uuid>,
    line: PayLine,
    minutes: Minutes,
    sources: Vec<Uuid>,
}

/// Commission sales collected for one commission line of the agreement.
struct Tally {
    line: PayLine,
    revenue: i64,
    commission: i64,
    sales: Vec<Uuid>,
}

struct Calc<'a> {
    input: &'a CalcInput,
    lines: Vec<PayLine>,
    entries: Vec<Dated>,
    warnings: Vec<String>,
}

impl Calc<'_> {
    fn push(&mut self, date: NaiveDate, line: PayLineOut) {
        self.entries.push(Dated { date, line });
    }

    /// Adds a warning unless the same message is already present.
    fn warn(&mut self, message: &str) {
        if !self.warnings.iter().any(|w| w == message) {
            self.warnings.push(message.to_string());
        }
    }

    /// The rate used for paid time off and holidays: the default line if hourly, else the first hourly line.
    fn default_hourly(&self) -> Option<Cents> {
        resolve_pay_line(&self.lines, None)
            .filter(|l| l.basis == PayBasis::Hourly)
            .or_else(|| self.lines.iter().find(|l| l.basis == PayBasis::Hourly))
            .map(|l| l.amount)
    }

    /// Rule 1 for employees: prices each worked item. Returns the work items for overtime, with their source ids.
    fn pay_shifts(&mut self) -> Vec<(WorkItem, Vec<Uuid>)> {
        let input = self.input;
        let mut items = Vec::new();
        let mut groups: BTreeMap<(NaiveDate, Option<Uuid>, i32), Group> = BTreeMap::new();
        for shift in &input.worked {
            let line = match &shift.pay_override {
                Some(o) => Some(to_line(-1, o)),
                None => resolve_pay_line(&self.lines, Some(shift.role_id)).cloned(),
            };
            let Some(line) = line else {
                self.warn("no pay line for role");
                items.push((
                    flat_item(shift.date, shift.minutes, Cents(0), "no pay line"),
                    vec![shift.id],
                ));
                continue;
            };
            match line.basis {
                PayBasis::Hourly => {
                    let amount = hourly_amount(line.amount, shift.minutes);
                    let mut l = plain(
                        EarningType::Regular,
                        amount,
                        format!(
                            "{} × {}/h = {}",
                            format_minutes(shift.minutes),
                            format_cents(line.amount),
                            format_cents(amount)
                        ),
                    );
                    l.role_id = Some(shift.role_id);
                    l.minutes = Some(shift.minutes);
                    l.rate = Some(line.amount);
                    l.source_ids = vec![shift.id];
                    self.push(shift.date, l);
                    items.push((
                        WorkItem {
                            date: shift.date,
                            minutes: shift.minutes,
                            pay: WorkPay::Hourly { rate: line.amount },
                            label: "hourly".into(),
                        },
                        vec![shift.id],
                    ));
                }
                PayBasis::PerShift => {
                    let mut l = plain(
                        EarningType::PerShift,
                        line.amount,
                        format!("Per shift: {} flat", format_cents(line.amount)),
                    );
                    l.role_id = Some(shift.role_id);
                    l.minutes = Some(shift.minutes);
                    l.source_ids = vec![shift.id];
                    self.push(shift.date, l);
                    items.push((
                        flat_item(shift.date, shift.minutes, line.amount, "per shift"),
                        vec![shift.id],
                    ));
                }
                PayBasis::PerEvent | PayBasis::ProjectFee | PayBasis::Daily => {
                    // Per event and project: one per (date, role). Daily: one per date.
                    let role = if line.basis == PayBasis::Daily {
                        None
                    } else {
                        Some(shift.role_id)
                    };
                    let group = groups
                        .entry((shift.date, role, line.position))
                        .or_insert_with(|| Group {
                            role_id: Some(shift.role_id),
                            line: line.clone(),
                            minutes: Minutes(0),
                            sources: Vec::new(),
                        });
                    group.minutes += shift.minutes;
                    group.sources.push(shift.id);
                }
                PayBasis::Salary => {
                    // Already paid in the salary line.
                    items.push((
                        flat_item(shift.date, shift.minutes, Cents(0), "salaried"),
                        vec![shift.id],
                    ));
                }
                PayBasis::PerUnit | PayBasis::Commission => {
                    self.warn(&format!(
                        "pay basis {} does not apply to worked shifts",
                        line.basis.as_str()
                    ));
                    items.push((
                        flat_item(shift.date, shift.minutes, Cents(0), "not payable"),
                        vec![shift.id],
                    ));
                }
            }
        }

        for ((date, _, _), g) in groups {
            let (earning, unit) = match g.line.basis {
                PayBasis::PerEvent => (EarningType::PerEvent, "event"),
                PayBasis::ProjectFee => (EarningType::ProjectFee, "project"),
                _ => (EarningType::Daily, "day"),
            };
            let amount = g.line.amount;
            let mut l = plain(
                earning,
                amount,
                format!(
                    "{} per {unit} × 1 = {} ({} worked)",
                    format_cents(amount),
                    format_cents(amount),
                    format_minutes(g.minutes)
                ),
            );
            l.role_id = g.role_id;
            l.minutes = Some(g.minutes);
            l.source_ids = g.sources.clone();
            self.push(date, l);
            items.push((flat_item(date, g.minutes, amount, unit), g.sources));
        }
        items
    }

    /// Rule 2: salary per pay period. Returns true when the agreement has a salary line for an employee.
    fn pay_salary(&mut self) -> bool {
        let input = self.input;
        let salary: Vec<PayLine> = self
            .lines
            .iter()
            .filter(|l| l.basis == PayBasis::Salary)
            .cloned()
            .collect();
        if salary.is_empty() {
            return false;
        }
        if input.worker_type == WorkerType::Contractor {
            self.warn("salary basis ignored for contractor");
            return false;
        }
        if input.flsa == Some(FlsaStatus::NonExempt) {
            self.warn("salary for a non-exempt employee: overtime is not computed from salary");
        }
        let periods = i128::from(input.periods_per_year);
        if periods == 0 {
            self.warn("periods_per_year must be positive");
            return true;
        }
        let end = input.period.1;
        for line in salary {
            let amount = cents(round_div(line.amount.0 as i128, periods));
            let mut l = plain(
                EarningType::Salary,
                amount,
                format!(
                    "Salary: {} ÷ {periods} periods = {}",
                    format_cents(line.amount),
                    format_cents(amount)
                ),
            );
            l.role_id = line.role_id;
            self.push(end, l);
        }
        true
    }

    /// Rule 7: paid time off and paid holidays for employees. Salaried employees get nothing here.
    fn pay_time_off(&mut self, has_salary: bool) {
        if has_salary {
            return;
        }
        let input = self.input;
        let rate = self.default_hourly();
        for &(date, minutes, paid) in &input.time_off {
            if !paid {
                continue;
            }
            let Some(rate) = rate else {
                self.warn("no hourly pay line for paid time off");
                continue;
            };
            let amount = hourly_amount(rate, minutes);
            let mut l = plain(
                EarningType::TimeOffPaid,
                amount,
                format!(
                    "Paid time off: {} × {}/h = {}",
                    format_minutes(minutes),
                    format_cents(rate),
                    format_cents(amount)
                ),
            );
            l.minutes = Some(minutes);
            l.rate = Some(rate);
            self.push(date, l);
        }
        for &(date, paid) in &input.holidays {
            if !paid {
                continue;
            }
            let Some(rate) = rate else {
                self.warn("no hourly pay line for paid holiday");
                continue;
            };
            let amount = hourly_amount(rate, STANDARD_DAY);
            let mut l = plain(
                EarningType::Holiday,
                amount,
                format!(
                    "Paid holiday, standard 8h day: {} × {}/h = {}",
                    format_minutes(STANDARD_DAY),
                    format_cents(rate),
                    format_cents(amount)
                ),
            );
            l.minutes = Some(STANDARD_DAY);
            l.rate = Some(rate);
            self.push(date, l);
        }
    }

    /// Rule 5: contractor work logs. No overtime and no minimum wage.
    fn pay_work_logs(&mut self) {
        let input = self.input;
        for &(id, date, role, qty, minutes, flat) in &input.work_logs {
            let Some(line) = resolve_pay_line(&self.lines, role).cloned() else {
                self.warn("no pay line for role");
                continue;
            };
            let mut l = match line.basis {
                PayBasis::PerUnit => {
                    let Some(q) = qty else {
                        self.warn("work log is missing a unit count");
                        continue;
                    };
                    let total = Cents(q.saturating_mul(line.amount.0));
                    let unit = unit_label(&line);
                    let mut l = plain(
                        EarningType::PerUnit,
                        total,
                        format!(
                            "{q} {unit} × {} = {}",
                            format_cents(line.amount),
                            format_cents(total)
                        ),
                    );
                    l.quantity = Some(q);
                    l.rate = Some(line.amount);
                    l
                }
                PayBasis::Hourly => {
                    let Some(m) = minutes else {
                        self.warn("work log is missing minutes");
                        continue;
                    };
                    let amount = hourly_amount(line.amount, m);
                    let mut l = plain(
                        EarningType::Regular,
                        amount,
                        format!(
                            "{} × {}/h = {}",
                            format_minutes(m),
                            format_cents(line.amount),
                            format_cents(amount)
                        ),
                    );
                    l.minutes = Some(m);
                    l.rate = Some(line.amount);
                    l
                }
                PayBasis::PerEvent
                | PayBasis::ProjectFee
                | PayBasis::PerShift
                | PayBasis::Daily => {
                    let earning = match line.basis {
                        PayBasis::PerEvent => EarningType::PerEvent,
                        PayBasis::ProjectFee => EarningType::ProjectFee,
                        PayBasis::PerShift => EarningType::PerShift,
                        _ => EarningType::Daily,
                    };
                    let amount = flat.unwrap_or(line.amount);
                    let why = if flat.is_some() {
                        "logged amount"
                    } else {
                        "flat rate, once per log"
                    };
                    let mut l = plain(earning, amount, format!("{why}: {}", format_cents(amount)));
                    l.minutes = minutes;
                    l
                }
                PayBasis::Salary | PayBasis::Commission => {
                    self.warn(&format!(
                        "pay basis {} does not apply to work logs",
                        line.basis.as_str()
                    ));
                    continue;
                }
            };
            l.role_id = role;
            l.source_ids = vec![id];
            self.push(date, l);
        }
    }

    /// Rule 6: commission sales, units, bonuses, reimbursements and adjustments. Fills `bonuses` with the
    /// non-discretionary amounts (commissions and bonuses) by date, for the regular rate.
    fn pay_inputs(&mut self, bonuses: &mut BTreeMap<NaiveDate, Cents>) {
        let input = self.input;
        let end = input.period.1;
        let mut tallies: BTreeMap<i32, Tally> = BTreeMap::new();
        for &(id, date, kind, amount) in &input.inputs {
            match kind {
                InputKind::CommissionSale { base, role_id } => {
                    let Some(revenue) = amount else {
                        self.warn("commission sale is missing a revenue amount");
                        continue;
                    };
                    let Some(line) = resolve_pay_line(&self.lines, role_id).cloned() else {
                        self.warn("no pay line for role");
                        continue;
                    };
                    let bps = match (line.basis, line.commission_base, line.commission_bps) {
                        (PayBasis::Commission, Some(b), Some(bps)) if b == base => bps,
                        _ => {
                            self.warn(
                                "commission sale basis does not match the agreement; skipped",
                            );
                            continue;
                        }
                    };
                    let commission = cents(round_div(revenue.0 as i128 * bps as i128, 10_000));
                    let tally = tallies.entry(line.position).or_insert_with(|| Tally {
                        line: line.clone(),
                        revenue: 0,
                        commission: 0,
                        sales: Vec::new(),
                    });
                    tally.revenue = tally.revenue.saturating_add(revenue.0);
                    tally.commission = tally.commission.saturating_add(commission.0);
                    tally.sales.push(id);
                    add_bonus(bonuses, date, commission);
                }
                InputKind::Units { role_id, quantity } => {
                    let Some(line) = resolve_pay_line(&self.lines, role_id).cloned() else {
                        self.warn("no pay line for role");
                        continue;
                    };
                    if line.basis != PayBasis::PerUnit {
                        self.warn("units have no per-unit pay line; skipped");
                        continue;
                    }
                    let total = Cents(quantity.saturating_mul(line.amount.0));
                    let unit = unit_label(&line);
                    let mut l = plain(
                        EarningType::PerUnit,
                        total,
                        format!(
                            "{quantity} {unit} × {} = {}",
                            format_cents(line.amount),
                            format_cents(total)
                        ),
                    );
                    l.quantity = Some(quantity);
                    l.rate = Some(line.amount);
                    l.role_id = role_id;
                    l.source_ids = vec![id];
                    self.push(date, l);
                }
                InputKind::Bonus { non_discretionary } => {
                    let Some(amt) = amount else {
                        self.warn("bonus input is missing an amount");
                        continue;
                    };
                    let kind = if non_discretionary {
                        "non-discretionary"
                    } else {
                        "discretionary"
                    };
                    let mut l = plain(
                        EarningType::Bonus,
                        amt,
                        format!("{kind} bonus: {}", format_cents(amt)),
                    );
                    l.source_ids = vec![id];
                    if non_discretionary {
                        add_bonus(bonuses, date, amt);
                    }
                    self.push(date, l);
                }
                InputKind::Reimbursement => {
                    let Some(amt) = amount else {
                        self.warn("reimbursement input is missing an amount");
                        continue;
                    };
                    let mut l = plain(
                        EarningType::Reimbursement,
                        amt,
                        format!(
                            "Reimbursement, not wages (excluded from overtime): {}",
                            format_cents(amt)
                        ),
                    );
                    l.source_ids = vec![id];
                    self.push(date, l);
                }
                InputKind::Adjustment => {
                    let Some(amt) = amount else {
                        self.warn("adjustment input is missing an amount");
                        continue;
                    };
                    let mut l = plain(
                        EarningType::Adjustment,
                        amt,
                        format!("Adjustment: {}", format_cents(amt)),
                    );
                    l.source_ids = vec![id];
                    self.push(date, l);
                }
            }
        }

        for tally in tallies.values() {
            if tally.sales.is_empty() {
                continue;
            }
            let base = tally.line.commission_base.map_or("sales", |b| b.as_str());
            let bps = tally.line.commission_bps.unwrap_or(0);
            let mut l = plain(
                EarningType::Commission,
                Cents(tally.commission),
                format!(
                    "Commission on {} {base} at {}: {} (rounded per sale)",
                    format_cents(Cents(tally.revenue)),
                    format_bps(bps),
                    format_cents(Cents(tally.commission))
                ),
            );
            l.role_id = tally.line.role_id;
            l.source_ids = tally.sales.clone();
            self.push(end, l);
        }

        // Draw: an advance against commission. Any shortfall of commission against the draw is paid as an adjustment.
        let draw_lines: Vec<PayLine> = self
            .lines
            .iter()
            .filter(|l| l.basis == PayBasis::Commission)
            .cloned()
            .collect();
        for line in draw_lines {
            let Some(draw) = line.draw else { continue };
            if draw.0 <= 0 {
                continue;
            }
            let earned = tallies.get(&line.position).map_or(0, |t| t.commission);
            if earned < draw.0 {
                let mut l = plain(
                    EarningType::Adjustment,
                    Cents(draw.0 - earned),
                    format!(
                        "Draw make-up: {} draw − {} commission = {} (draw is not recoverable in v0.4)",
                        format_cents(draw),
                        format_cents(Cents(earned)),
                        format_cents(Cents(draw.0 - earned))
                    ),
                );
                l.role_id = line.role_id;
                self.push(end, l);
            }
        }
    }

    /// Rules 3 and 4: overtime and minimum wage, for employees. Only weeks whose last day falls in the period are paid
    /// here. Returns all workweek results computed for the period.
    fn pay_weeks(
        &mut self,
        mut items: Vec<(WorkItem, Vec<Uuid>)>,
        bonuses: &BTreeMap<NaiveDate, Cents>,
        has_salary: bool,
    ) -> Vec<WeekResult> {
        let input = self.input;
        let (start, end) = input.period;
        let eligible = input.flsa == Some(FlsaStatus::NonExempt);
        let threshold = Minutes(i64::from(rules::overtime_weekly_hours(&input.state)) * 60);

        // A workweek that started in the previous period has its earlier hours in `prior_weeks`. Carry them in as one
        // item so the whole week is measured together. The later period pays the premium.
        for prior in &input.prior_weeks {
            let last = workweek(prior.week_start).1;
            if prior.week_start < start && last >= start && last <= end {
                items.push((
                    WorkItem {
                        date: prior.week_start,
                        minutes: prior.total_minutes,
                        pay: WorkPay::Flat {
                            amount: prior.straight_time,
                        },
                        label: "earlier part of workweek (prior period)".into(),
                    },
                    Vec::new(),
                ));
            }
        }

        let mut sources: BTreeMap<NaiveDate, Vec<Uuid>> = BTreeMap::new();
        let work: Vec<WorkItem> = items
            .into_iter()
            .map(|(item, ids)| {
                sources
                    .entry(workweek(item.date).0)
                    .or_default()
                    .extend(ids);
                item
            })
            .collect();
        let weeks = overtime::compute_weeks(work, bonuses, threshold, eligible);

        for week in &weeks {
            let last = workweek(week.week_start).1;
            if last < start || last > end {
                continue;
            }
            if eligible && week.overtime_minutes.0 > 0 {
                let mut l = plain(
                    EarningType::Overtime,
                    week.overtime_premium,
                    format!(
                        "Overtime, week of {}: {} over the {} threshold; premium = half the regular rate ({}/h) × {} = {}",
                        week.week_start,
                        format_minutes(week.overtime_minutes),
                        format_minutes(threshold),
                        format_cents(week.regular_rate_per_hour),
                        format_minutes(week.overtime_minutes),
                        format_cents(week.overtime_premium)
                    ),
                );
                l.minutes = Some(week.overtime_minutes);
                l.rate = Some(week.regular_rate_per_hour);
                self.push(last, l);
            }
            if input.worker_type == WorkerType::Employee && !has_salary {
                let minimum = rules::minimum_wage(&input.state, last).cents;
                let shortfall = overtime::minimum_wage_shortfall(week, minimum);
                if shortfall.0 > 0 {
                    let required = cents(round_div(
                        minimum.0 as i128 * week.total_minutes.0 as i128,
                        60,
                    ));
                    let mut l = plain(
                        EarningType::MinimumWageMakeUp,
                        shortfall,
                        format!(
                            "Minimum wage make-up, week of {}: {} required ({}/h × {}), {} straight-time pay, {} short",
                            week.week_start,
                            format_cents(required),
                            format_cents(minimum),
                            format_minutes(week.total_minutes),
                            format_cents(week.straight_time),
                            format_cents(shortfall)
                        ),
                    );
                    l.source_ids = sources.get(&week.week_start).cloned().unwrap_or_default();
                    self.push(last, l);
                }
            }
        }
        weeks
    }
}

/// A pay line with no date-specific fields set.
fn plain(earning: EarningType, amount: Cents, explanation: String) -> PayLineOut {
    PayLineOut {
        earning,
        role_id: None,
        minutes: None,
        quantity: None,
        rate: None,
        amount,
        explanation,
        source_ids: Vec::new(),
    }
}

/// A flat work item for overtime purposes.
fn flat_item(date: NaiveDate, minutes: Minutes, amount: Cents, label: &str) -> WorkItem {
    WorkItem {
        date,
        minutes,
        pay: WorkPay::Flat { amount },
        label: label.to_string(),
    }
}

/// Converts a submitted pay line to the stored shape that `resolve_pay_line` reads. The id is nil and the position is
/// the index in the agreement (-1 for a per-shift override).
fn to_line(position: i32, l: &PayLineInput) -> PayLine {
    PayLine {
        id: Uuid::nil(),
        role_id: l.role_id,
        basis: l.basis,
        amount: l.amount,
        unit_label: l.unit_label.clone(),
        commission_bps: l.commission_bps,
        commission_base: l.commission_base,
        draw: l.draw,
        overtime_eligible: l.overtime_eligible,
        description: l.description.clone(),
        position,
    }
}

/// Hourly pay for `minutes` at `rate` per hour, rounded half away from zero. Matches the per-item rounding in
/// `overtime::compute_week`.
fn hourly_amount(rate: Cents, minutes: Minutes) -> Cents {
    cents(round_div(rate.0 as i128 * minutes.0 as i128, 60))
}

/// The unit label of a per-unit line, defaulting to "unit".
fn unit_label(line: &PayLine) -> String {
    line.unit_label
        .clone()
        .unwrap_or_else(|| "unit".to_string())
}

/// Basis points as a percentage: `1000` is `"10.00%"`.
fn format_bps(bps: i32) -> String {
    format!("{}.{:02}%", bps / 100, bps % 100)
}

/// Adds `amount` to the bonus map for `date`.
fn add_bonus(map: &mut BTreeMap<NaiveDate, Cents>, date: NaiveDate, amount: Cents) {
    let total = map.entry(date).or_insert(Cents(0));
    total.0 = total.0.saturating_add(amount.0);
}

/// Divides `n` by `d` (d > 0), rounding half away from zero.
fn round_div(n: i128, d: i128) -> i128 {
    let negative = (n < 0) != (d < 0);
    let (n, d) = (n.abs(), d.abs());
    let q = (2 * n + d) / (2 * d);
    if negative { -q } else { q }
}

/// Converts an `i128` amount to `Cents`, saturating at the `i64` bounds.
fn cents(v: i128) -> Cents {
    Cents(i64::try_from(v).unwrap_or(if v < 0 { i64::MIN } else { i64::MAX }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    fn day(m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, m, d).unwrap()
    }

    fn line(role: Option<Uuid>, basis: PayBasis, amount: i64) -> PayLineInput {
        PayLineInput {
            role_id: role,
            basis,
            amount: Cents(amount),
            unit_label: None,
            commission_bps: None,
            commission_base: None,
            draw: None,
            overtime_eligible: false,
            description: None,
        }
    }

    fn shift(n: u128, date: NaiveDate, role: Uuid, hours: i64) -> WorkedShift {
        WorkedShift {
            id: id(n),
            date,
            role_id: role,
            minutes: Minutes(hours * 60),
            pay_override: None,
        }
    }

    /// A week of 1 to 7 March 2026 (Sunday to Saturday) in Texas, where the federal rules apply.
    fn input(worker: WorkerType, flsa: Option<FlsaStatus>, lines: Vec<PayLineInput>) -> CalcInput {
        CalcInput {
            worker_type: worker,
            flsa,
            state: "TX".into(),
            period: (day(3, 1), day(3, 7)),
            agreement_lines: lines,
            worked: Vec::new(),
            work_logs: Vec::new(),
            inputs: Vec::new(),
            time_off: Vec::new(),
            holidays: Vec::new(),
            periods_per_year: 52,
            prior_weeks: Vec::new(),
        }
    }

    fn sum(res: &CalcResult, earning: EarningType) -> i64 {
        res.lines
            .iter()
            .filter(|l| l.earning == earning)
            .map(|l| l.amount.0)
            .sum()
    }

    fn count(res: &CalcResult, earning: EarningType) -> usize {
        res.lines.iter().filter(|l| l.earning == earning).count()
    }

    #[test]
    fn hourly_week_with_overtime() {
        let r = id(100);
        let mut i = input(
            WorkerType::Employee,
            Some(FlsaStatus::NonExempt),
            vec![line(None, PayBasis::Hourly, 2500)],
        );
        // 5 × 10h at $25.00 = 50h. Overtime 10h. Premium = ½ × $25.00 × 10 = $125.00.
        i.worked = (2..=6)
            .zip(10..)
            .map(|(d, n)| shift(n, day(3, d), r, 10))
            .collect();
        let res = calculate(&i);
        assert_eq!(sum(&res, EarningType::Regular), 125_000);
        assert_eq!(sum(&res, EarningType::Overtime), 12_500);
        assert_eq!(res.gross, Cents(137_500));
        assert_eq!(res.weeks[0].overtime_minutes, Minutes(600));
        assert!(res.warnings.is_empty());
    }

    #[test]
    fn two_roles_overtime_uses_weighted_rate() {
        let (a, b) = (id(1), id(2));
        let mut i = input(
            WorkerType::Employee,
            Some(FlsaStatus::NonExempt),
            vec![
                line(Some(a), PayBasis::Hourly, 2000),
                line(Some(b), PayBasis::Hourly, 3000),
            ],
        );
        // Role A: 3 × 10h at $20 = $600. Role B: 2 × 10h at $30 = $600. 50h, $1,200 straight time, rate $24/h.
        // Overtime 10h × ½ × $24 = $120.00.
        i.worked = vec![
            shift(10, day(3, 2), a, 10),
            shift(11, day(3, 3), a, 10),
            shift(12, day(3, 4), a, 10),
            shift(13, day(3, 5), b, 10),
            shift(14, day(3, 6), b, 10),
        ];
        let res = calculate(&i);
        assert_eq!(res.weeks[0].regular_rate_per_hour, Cents(2400));
        assert_eq!(sum(&res, EarningType::Overtime), 12_000);
        assert_eq!(sum(&res, EarningType::Regular), 120_000);
    }

    #[test]
    fn per_event_employee_with_overtime() {
        let r = id(100);
        let mut i = input(
            WorkerType::Employee,
            Some(FlsaStatus::NonExempt),
            vec![line(None, PayBasis::PerEvent, 10_000)],
        );
        // 5 events × 10h = 50h, $500 flat. Rate $10/h. Overtime 10h × ½ × $10 = $50.00.
        i.worked = (2..=6)
            .zip(10..)
            .map(|(d, n)| shift(n, day(3, d), r, 10))
            .collect();
        let res = calculate(&i);
        assert_eq!(count(&res, EarningType::PerEvent), 5);
        assert_eq!(sum(&res, EarningType::PerEvent), 50_000);
        assert_eq!(sum(&res, EarningType::Overtime), 5_000);
    }

    #[test]
    fn exempt_salary_biweekly() {
        // $52,000 ÷ 26 = $2,000.00 per period. No overtime for exempt salaried employees.
        let mut i = input(
            WorkerType::Employee,
            Some(FlsaStatus::Exempt),
            vec![line(None, PayBasis::Salary, 5_200_000)],
        );
        i.period = (day(3, 1), day(3, 14));
        i.periods_per_year = 26;
        let res = calculate(&i);
        assert_eq!(sum(&res, EarningType::Salary), 200_000);
        assert_eq!(sum(&res, EarningType::Overtime), 0);
        assert_eq!(res.gross, Cents(200_000));
    }

    #[test]
    fn exempt_employee_gets_no_overtime() {
        let r = id(100);
        let mut i = input(
            WorkerType::Employee,
            Some(FlsaStatus::Exempt),
            vec![line(None, PayBasis::Hourly, 2500)],
        );
        i.worked = (2..=7)
            .zip(10..)
            .map(|(d, n)| shift(n, day(3, d), r, 10))
            .collect();
        let res = calculate(&i);
        assert_eq!(sum(&res, EarningType::Overtime), 0);
        assert_eq!(res.weeks[0].overtime_minutes, Minutes(0));
    }

    #[test]
    fn contractor_per_unit() {
        // 1,200 images × $0.50 = $600.00.
        let mut i = input(
            WorkerType::Contractor,
            None,
            vec![PayLineInput {
                unit_label: Some("image".into()),
                ..line(None, PayBasis::PerUnit, 50)
            }],
        );
        i.work_logs = vec![(id(50), day(3, 2), None, Some(1200), None, None)];
        let res = calculate(&i);
        assert_eq!(sum(&res, EarningType::PerUnit), 60_000);
        assert!(res.lines[0].explanation.contains("$600.00"));
        assert!(res.weeks.is_empty());
    }

    #[test]
    fn contractor_hourly_has_no_overtime() {
        let mut i = input(
            WorkerType::Contractor,
            None,
            vec![line(None, PayBasis::Hourly, 2500)],
        );
        i.work_logs = vec![(id(80), day(3, 2), None, None, Some(Minutes(3000)), None)];
        let res = calculate(&i);
        assert_eq!(sum(&res, EarningType::Regular), 125_000);
        assert_eq!(sum(&res, EarningType::Overtime), 0);
    }

    fn commission_line(base: CommissionBase, draw: Option<Cents>) -> PayLineInput {
        PayLineInput {
            commission_bps: Some(1000),
            commission_base: Some(base),
            draw,
            ..line(None, PayBasis::Commission, 0)
        }
    }

    #[test]
    fn commission_with_draw_pays_make_up() {
        // 10% of $12,000 collected = $1,200. Draw $1,500, so a $300 draw make-up.
        let mut i = input(
            WorkerType::Contractor,
            None,
            vec![commission_line(
                CommissionBase::Collected,
                Some(Cents(150_000)),
            )],
        );
        i.inputs = (2..=4)
            .map(|d| {
                (
                    id(60 + u128::from(d)),
                    day(3, d),
                    InputKind::CommissionSale {
                        base: CommissionBase::Collected,
                        role_id: None,
                    },
                    Some(Cents(400_000)),
                )
            })
            .collect();
        let res = calculate(&i);
        assert_eq!(sum(&res, EarningType::Commission), 120_000);
        assert_eq!(sum(&res, EarningType::Adjustment), 30_000);
        assert_eq!(res.gross, Cents(150_000));
        assert!(res.warnings.is_empty());
    }

    #[test]
    fn commission_basis_mismatch_is_skipped() {
        let mut i = input(
            WorkerType::Contractor,
            None,
            vec![commission_line(CommissionBase::Collected, None)],
        );
        i.inputs = vec![(
            id(61),
            day(3, 2),
            InputKind::CommissionSale {
                base: CommissionBase::Booked,
                role_id: None,
            },
            Some(Cents(400_000)),
        )];
        let res = calculate(&i);
        assert!(res.lines.is_empty());
        assert_eq!(
            res.warnings,
            vec!["commission sale basis does not match the agreement; skipped".to_string()]
        );
    }

    #[test]
    fn minimum_wage_make_up_for_per_event_employee() {
        // One 10h event paid $5.00. Minimum wage × 10h is required, the difference is the make-up.
        let r = id(100);
        let mut i = input(
            WorkerType::Employee,
            Some(FlsaStatus::Exempt),
            vec![line(None, PayBasis::PerEvent, 500)],
        );
        i.worked = vec![shift(10, day(3, 2), r, 10)];
        let min = rules::minimum_wage("TX", day(3, 7)).cents.0;
        let res = calculate(&i);
        assert_eq!(sum(&res, EarningType::MinimumWageMakeUp), min * 10 - 500);
    }

    #[test]
    fn paid_time_off_and_holiday() {
        // 8h at $20.00 = $160.00 for time off. A paid holiday is one standard 8h day, also $160.00.
        let mut i = input(
            WorkerType::Employee,
            Some(FlsaStatus::Exempt),
            vec![line(None, PayBasis::Hourly, 2000)],
        );
        i.time_off = vec![
            (day(3, 2), Minutes(480), true),
            (day(3, 3), Minutes(480), false),
        ];
        i.holidays = vec![(day(3, 4), true)];
        let res = calculate(&i);
        assert_eq!(sum(&res, EarningType::TimeOffPaid), 16_000);
        assert_eq!(sum(&res, EarningType::Holiday), 16_000);
        assert_eq!(res.gross, Cents(32_000));
    }

    #[test]
    fn week_spanning_periods_is_paid_in_later_period() {
        let r = id(100);
        let mut a = input(
            WorkerType::Employee,
            Some(FlsaStatus::NonExempt),
            vec![line(None, PayBasis::Hourly, 2500)],
        );
        a.period = (day(2, 22), day(3, 3));
        a.worked = (1..=3)
            .zip(200..)
            .map(|(d, n)| shift(n, day(3, d), r, 10))
            .collect();
        let ra = calculate(&a);
        // The week of 1 March ends on 7 March, after period A: nothing is paid for it yet.
        assert_eq!(sum(&ra, EarningType::Overtime), 0);
        assert_eq!(sum(&ra, EarningType::Regular), 75_000);

        let mut b = input(
            WorkerType::Employee,
            Some(FlsaStatus::NonExempt),
            vec![line(None, PayBasis::Hourly, 2500)],
        );
        b.period = (day(3, 4), day(3, 14));
        b.worked = (4..=6)
            .zip(300..)
            .map(|(d, n)| shift(n, day(3, d), r, 10))
            .collect();
        b.prior_weeks = ra.weeks.clone();
        let rb = calculate(&b);
        // The whole week is 60h: $1,500 straight time, 20h overtime, premium ½ × $25 × 20 = $250.00.
        assert_eq!(sum(&rb, EarningType::Overtime), 25_000);
        assert_eq!(sum(&rb, EarningType::Regular), 75_000);
        let week = rb.weeks.iter().find(|w| w.week_start == day(3, 1)).unwrap();
        assert_eq!(week.overtime_minutes, Minutes(1200));
    }

    #[test]
    fn reimbursement_excluded_from_overtime() {
        // 5 × 10h at $25.00: overtime premium $125.00. A $400.00 reimbursement is paid but not in the regular rate.
        let r = id(100);
        let mut i = input(
            WorkerType::Employee,
            Some(FlsaStatus::NonExempt),
            vec![line(None, PayBasis::Hourly, 2500)],
        );
        i.worked = (2..=6)
            .zip(10..)
            .map(|(d, n)| shift(n, day(3, d), r, 10))
            .collect();
        i.inputs = vec![(
            id(70),
            day(3, 6),
            InputKind::Reimbursement,
            Some(Cents(40_000)),
        )];
        let res = calculate(&i);
        assert_eq!(sum(&res, EarningType::Overtime), 12_500);
        assert_eq!(sum(&res, EarningType::Reimbursement), 40_000);
        assert_eq!(res.gross, Cents(177_500));
    }

    #[test]
    fn non_discretionary_bonus_raises_premium_discretionary_does_not() {
        let r = id(100);
        let base = || {
            let mut i = input(
                WorkerType::Employee,
                Some(FlsaStatus::NonExempt),
                vec![line(None, PayBasis::Hourly, 2500)],
            );
            i.worked = (2..=6)
                .zip(10..)
                .map(|(d, n)| shift(n, day(3, d), r, 10))
                .collect();
            i
        };
        // Non-discretionary $200.00 is in the regular rate: $1,450 ÷ 50h = $29/h, premium 10h × ½ × $29 = $145.00.
        let mut nd = base();
        nd.inputs = vec![(
            id(71),
            day(3, 6),
            InputKind::Bonus {
                non_discretionary: true,
            },
            Some(Cents(20_000)),
        )];
        assert_eq!(sum(&calculate(&nd), EarningType::Overtime), 14_500);

        // Discretionary bonuses are paid but stay out of the regular rate.
        let mut d = base();
        d.inputs = vec![(
            id(72),
            day(3, 6),
            InputKind::Bonus {
                non_discretionary: false,
            },
            Some(Cents(20_000)),
        )];
        let res = calculate(&d);
        assert_eq!(sum(&res, EarningType::Overtime), 12_500);
        assert_eq!(sum(&res, EarningType::Bonus), 20_000);
    }

    #[test]
    fn missing_pay_line_warns_and_pays_zero() {
        let r = id(100);
        let mut i = input(
            WorkerType::Employee,
            Some(FlsaStatus::Exempt),
            vec![line(Some(id(9)), PayBasis::Hourly, 2000)],
        );
        i.worked = vec![shift(10, day(3, 2), r, 8)];
        let res = calculate(&i);
        // The 8h item pays nothing. The week is still owed the minimum wage: 8 × $7.25 = $58.00.
        assert_eq!(sum(&res, EarningType::Regular), 0);
        let min = rules::minimum_wage("TX", day(3, 7)).cents.0;
        assert_eq!(sum(&res, EarningType::MinimumWageMakeUp), min * 8);
        assert_eq!(res.gross, Cents(min * 8));
        assert_eq!(res.warnings, vec!["no pay line for role".to_string()]);
    }

    #[test]
    fn pay_override_wins_over_agreement() {
        let r = id(100);
        let mut i = input(
            WorkerType::Employee,
            Some(FlsaStatus::Exempt),
            vec![line(None, PayBasis::Hourly, 2000)],
        );
        i.worked = vec![WorkedShift {
            pay_override: Some(line(None, PayBasis::Hourly, 3000)),
            ..shift(10, day(3, 2), r, 1)
        }];
        let res = calculate(&i);
        assert_eq!(sum(&res, EarningType::Regular), 3_000);
        assert!(res.lines[0].explanation.contains("$30.00/h"));
    }

    #[test]
    fn daily_pays_once_per_date() {
        let r = id(100);
        let mut i = input(
            WorkerType::Employee,
            Some(FlsaStatus::Exempt),
            vec![line(None, PayBasis::Daily, 10_000)],
        );
        i.worked = vec![
            shift(10, day(3, 2), r, 4),
            shift(11, day(3, 2), r, 4),
            shift(12, day(3, 3), r, 4),
        ];
        let res = calculate(&i);
        assert_eq!(count(&res, EarningType::Daily), 2);
        assert_eq!(sum(&res, EarningType::Daily), 20_000);
    }
}
