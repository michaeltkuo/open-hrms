//! Overtime and regular-rate engine (WP-307). See docs/engineering/v0.3-v0.5-design.md (module `overtime`).
//!
//! Pure functions: no I/O, no database. Pay runs (WP-403/404) call these.
//!
//! FLSA background (29 CFR 778): overtime is owed for hours over the weekly threshold in a workweek. The regular
//! rate is all straight-time pay for the week divided by all hours worked. Straight-time pay already covers every
//! hour, so the overtime premium is `0.5 × regular rate × overtime hours`.
//!
//! Arithmetic is done in `i128`. Rounding is half away from zero and happens only at the points named on each item.
use std::collections::BTreeMap;

use chrono::NaiveDate;

use crate::money::Cents;
use crate::time::{Minutes, workweek};

/// How a work item is paid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkPay {
    /// Paid per hour worked at `rate` (cents per hour).
    Hourly { rate: Cents },
    /// A flat amount for the item: per event, shift, day, unit or commission piece.
    Flat { amount: Cents },
}

/// One unit of paid work (a shift, an event, a day, a unit count, ...).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkItem {
    pub date: NaiveDate,
    pub minutes: Minutes,
    pub pay: WorkPay,
    pub label: String,
}

/// All inputs for one workweek.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WeekInput {
    /// The Sunday that starts the workweek.
    pub week_start: NaiveDate,
    pub items: Vec<WorkItem>,
    /// Non-discretionary bonuses, already allocated to this week.
    pub bonuses: Cents,
    /// 40h = 2400 minutes for FLSA weeks; see `hrms_core::rules::overtime_weekly_hours`.
    pub threshold_minutes: Minutes,
    /// False for exempt employees and contractors: no overtime is computed.
    pub overtime_eligible: bool,
}

/// The computed pay picture for one workweek.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WeekResult {
    pub week_start: NaiveDate,
    pub total_minutes: Minutes,
    pub regular_minutes: Minutes,
    pub overtime_minutes: Minutes,
    /// Σ hourly (rate × minutes / 60, rounded per item) + Σ flat + bonuses.
    pub straight_time: Cents,
    /// `straight_time × 60 / total_minutes`, rounded once. Display value; 0 when there are no minutes.
    pub regular_rate_per_hour: Cents,
    /// `straight_time × overtime_minutes / (2 × total_minutes)`, rounded once.
    pub overtime_premium: Cents,
    /// Human-readable lines describing the computation.
    pub explanation: Vec<String>,
}

/// Computes one workweek's straight-time pay, regular rate and overtime premium.
pub fn compute_week(input: &WeekInput) -> WeekResult {
    let mut total = Minutes(0);
    let mut hourly: i128 = 0;
    let mut flat: i128 = 0;
    for item in &input.items {
        total += item.minutes;
        match item.pay {
            WorkPay::Hourly { rate } => {
                hourly += div_round(rate.0 as i128 * item.minutes.0 as i128, 60);
            }
            WorkPay::Flat { amount } => flat += amount.0 as i128,
        }
    }
    let bonuses = input.bonuses.0 as i128;
    let straight = hourly + flat + bonuses;

    let overtime = if input.overtime_eligible {
        (total.0 - input.threshold_minutes.0).max(0)
    } else {
        0
    };
    let regular = total.0 - overtime;

    let rate = if total.0 > 0 {
        div_round(straight * 60, total.0 as i128)
    } else {
        0
    };
    let premium = if total.0 > 0 && overtime > 0 {
        div_round(straight * overtime as i128, 2 * total.0 as i128)
    } else {
        0
    };

    let straight_time = to_cents(straight);
    let regular_rate_per_hour = to_cents(rate);
    let overtime_premium = to_cents(premium);

    let mut explanation = vec![format!(
        "Workweek starting {}: {} worked ({} regular, {} overtime)",
        input.week_start,
        format_minutes(total),
        format_minutes(Minutes(regular)),
        format_minutes(Minutes(overtime)),
    )];
    explanation.push(format!(
        "Straight-time pay: {} (hourly {}, flat {}, bonuses {})",
        format_cents(straight_time),
        format_cents(to_cents(hourly)),
        format_cents(to_cents(flat)),
        format_cents(input.bonuses),
    ));
    if total.0 > 0 {
        explanation.push(format!(
            "Regular rate: {} ÷ {} = {}/h",
            format_cents(straight_time),
            format_minutes(total),
            format_cents(regular_rate_per_hour),
        ));
    } else {
        explanation.push("No hours worked this week.".to_string());
    }
    if !input.overtime_eligible {
        explanation.push("Overtime not applicable (exempt or contractor).".to_string());
    } else if overtime > 0 {
        explanation.push(format!(
            "Overtime premium: half the regular rate for {} over {} = {}",
            format_minutes(Minutes(overtime)),
            format_minutes(input.threshold_minutes),
            format_cents(overtime_premium),
        ));
    } else {
        explanation.push(format!(
            "No overtime: under the {} threshold.",
            format_minutes(input.threshold_minutes)
        ));
    }

    WeekResult {
        week_start: input.week_start,
        total_minutes: total,
        regular_minutes: Minutes(regular),
        overtime_minutes: Minutes(overtime),
        straight_time,
        regular_rate_per_hour,
        overtime_premium,
        explanation,
    }
}

/// Groups items by Sunday-start workweek, then computes each week.
///
/// `bonuses` maps a date to the bonus allocated to the workweek containing it; amounts on the same workweek are
/// summed. A week that has bonuses but no items is still returned, with zero minutes. Results are sorted by
/// `week_start`.
pub fn compute_weeks(
    items: Vec<WorkItem>,
    bonuses: &BTreeMap<NaiveDate, Cents>,
    threshold: Minutes,
    eligible: bool,
) -> Vec<WeekResult> {
    let mut grouped: BTreeMap<NaiveDate, Vec<WorkItem>> = BTreeMap::new();
    for item in items {
        let (start, _) = workweek(item.date);
        grouped.entry(start).or_default().push(item);
    }
    let mut bonus_by_week: BTreeMap<NaiveDate, i64> = BTreeMap::new();
    for (date, amount) in bonuses {
        let (start, _) = workweek(*date);
        *bonus_by_week.entry(start).or_default() += amount.0;
        grouped.entry(start).or_default();
    }

    grouped
        .into_iter()
        .map(|(week_start, items)| {
            let bonus = Cents(bonus_by_week.get(&week_start).copied().unwrap_or(0));
            compute_week(&WeekInput {
                week_start,
                items,
                bonuses: bonus,
                threshold_minutes: threshold,
                overtime_eligible: eligible,
            })
        })
        .collect()
}

/// FLSA minimum-wage check for a week: if `straight_time < min_rate × total_hours`, the shortfall in cents, else 0.
pub fn minimum_wage_shortfall(week: &WeekResult, min_rate_per_hour: Cents) -> Cents {
    let required = div_round(
        min_rate_per_hour.0 as i128 * week.total_minutes.0 as i128,
        60,
    );
    let shortfall = (required - week.straight_time.0 as i128).max(0);
    to_cents(shortfall)
}

/// Formats cents as dollars with thousands separators: `"$1,040.00"`, negative `"-$5.00"`.
pub fn format_cents(c: Cents) -> String {
    let v = c.0 as i128;
    let sign = if v < 0 { "-" } else { "" };
    let abs = v.abs();
    let dollars = abs / 100;
    let cents = abs % 100;
    let digits = dollars.to_string();
    let mut grouped = String::new();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(ch);
    }
    format!("{sign}${grouped}.{cents:02}")
}

/// Formats minutes as hours and minutes: `"45h 00m"`, negative `"-1h 30m"`.
pub fn format_minutes(m: Minutes) -> String {
    let sign = if m.0 < 0 { "-" } else { "" };
    let abs = m.0.unsigned_abs();
    format!("{sign}{}h {:02}m", abs / 60, abs % 60)
}

/// Divides `n` by `d` (d != 0), rounding half away from zero.
fn div_round(n: i128, d: i128) -> i128 {
    let negative = (n < 0) != (d < 0);
    let (n, d) = (n.abs(), d.abs());
    let q = (2 * n + d) / (2 * d);
    if negative { -q } else { q }
}

/// Converts an `i128` amount to `Cents`, saturating at the `i64` bounds.
fn to_cents(v: i128) -> Cents {
    Cents(i64::try_from(v).unwrap_or(if v < 0 { i64::MIN } else { i64::MAX }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::overtime_weekly_hours;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    /// 2026-12-06 is a Sunday.
    fn sunday() -> NaiveDate {
        d(2026, 12, 6)
    }

    fn hourly(minutes: i64, rate: i64) -> WorkItem {
        WorkItem {
            date: sunday(),
            minutes: Minutes(minutes),
            pay: WorkPay::Hourly { rate: Cents(rate) },
            label: "shift".into(),
        }
    }

    fn flat(minutes: i64, amount: i64) -> WorkItem {
        WorkItem {
            date: sunday(),
            minutes: Minutes(minutes),
            pay: WorkPay::Flat {
                amount: Cents(amount),
            },
            label: "event".into(),
        }
    }

    fn week(items: Vec<WorkItem>, bonuses: i64, eligible: bool) -> WeekInput {
        WeekInput {
            week_start: sunday(),
            items,
            bonuses: Cents(bonuses),
            threshold_minutes: Minutes(2400),
            overtime_eligible: eligible,
        }
    }

    /// (total minutes, overtime minutes, straight time, regular rate, premium)
    type Expect = (i64, i64, i64, i64, i64);

    #[test]
    fn compute_week_table() {
        let cases: Vec<(&str, WeekInput, Expect)> = vec![
            (
                "40h at $20: no overtime",
                week(vec![hourly(2400, 2000)], 0, true),
                (2400, 0, 80000, 2000, 0),
            ),
            (
                "45h at $20: premium 5000, total pay $950.00",
                week(vec![hourly(2700, 2000)], 0, true),
                (2700, 300, 90000, 2000, 5000),
            ),
            (
                "two rates: 30h at $20 + 15h at $30",
                week(vec![hourly(1800, 2000), hourly(900, 3000)], 0, true),
                (2700, 300, 105000, 2333, 5833),
            ),
            (
                "per-event: 3 events at $200 flat, 46h",
                week(
                    vec![flat(920, 20000), flat(920, 20000), flat(920, 20000)],
                    0,
                    true,
                ),
                (2760, 360, 60000, 1304, 3913),
            ),
            (
                "bonus $100 with 50h at $15",
                week(vec![hourly(3000, 1500)], 10000, true),
                (3000, 600, 85000, 1700, 8500),
            ),
            (
                "exempt: 50h at $20 gets no premium",
                week(vec![hourly(3000, 2000)], 0, false),
                (3000, 0, 100000, 2000, 0),
            ),
            (
                "one minute at $20 rounds per item to 33",
                week(vec![hourly(1, 2000)], 0, true),
                (1, 0, 33, 1980, 0),
            ),
            (
                "no hours: only the bonus is straight time",
                week(vec![], 5000, true),
                (0, 0, 5000, 0, 0),
            ),
        ];
        for (name, input, (total, ot, straight, rate, premium)) in cases {
            let r = compute_week(&input);
            assert_eq!(r.total_minutes, Minutes(total), "{name}: total");
            assert_eq!(r.overtime_minutes, Minutes(ot), "{name}: overtime");
            assert_eq!(r.regular_minutes, Minutes(total - ot), "{name}: regular");
            assert_eq!(r.straight_time, Cents(straight), "{name}: straight");
            assert_eq!(r.regular_rate_per_hour, Cents(rate), "{name}: rate");
            assert_eq!(r.overtime_premium, Cents(premium), "{name}: premium");
            assert!(!r.explanation.is_empty(), "{name}: explanation");
        }
    }

    #[test]
    fn explanation_shows_regular_rate() {
        let r = compute_week(&week(vec![flat(2700, 104000)], 0, true));
        assert!(
            r.explanation
                .contains(&"Regular rate: $1,040.00 ÷ 45h 00m = $23.11/h".to_string()),
            "{:?}",
            r.explanation
        );
    }

    #[test]
    fn threshold_comes_from_state_rules() {
        // Florida and Georgia add nothing: the weekly threshold is the FLSA 40 hours.
        for state in ["FL", "GA"] {
            let minutes = Minutes(overtime_weekly_hours(state) as i64 * 60);
            let r = compute_week(&WeekInput {
                week_start: sunday(),
                items: vec![hourly(2700, 2000)],
                bonuses: Cents(0),
                threshold_minutes: minutes,
                overtime_eligible: true,
            });
            assert_eq!(r.overtime_minutes, Minutes(300), "{state}");
        }
    }

    #[test]
    fn items_split_across_two_workweeks() {
        let sat = WorkItem {
            date: d(2026, 12, 12),
            minutes: Minutes(1800),
            pay: WorkPay::Hourly { rate: Cents(2000) },
            label: "sat".into(),
        };
        let sun = WorkItem {
            date: d(2026, 12, 13),
            minutes: Minutes(1800),
            pay: WorkPay::Hourly { rate: Cents(2000) },
            label: "sun".into(),
        };
        let weeks = compute_weeks(vec![sun, sat], &BTreeMap::new(), Minutes(2400), true);
        assert_eq!(weeks.len(), 2);
        assert_eq!(weeks[0].week_start, d(2026, 12, 6));
        assert_eq!(weeks[1].week_start, d(2026, 12, 13));
        assert_eq!(weeks[0].total_minutes, Minutes(1800));
        assert_eq!(weeks[1].total_minutes, Minutes(1800));
        assert_eq!(weeks[0].straight_time, Cents(60000));
        assert_eq!(weeks[1].straight_time, Cents(60000));
    }

    #[test]
    fn bonuses_are_allocated_to_their_workweek() {
        let items = vec![hourly(2400, 2000)];
        let mut bonuses = BTreeMap::new();
        // Wednesday 2026-12-09 belongs to the week starting 2026-12-06.
        bonuses.insert(d(2026, 12, 9), Cents(10000));
        // A bonus in a week with no items is still returned.
        bonuses.insert(d(2026, 12, 20), Cents(2500));
        let weeks = compute_weeks(items, &bonuses, Minutes(2400), true);
        assert_eq!(weeks.len(), 2);
        assert_eq!(weeks[0].straight_time, Cents(90000));
        assert_eq!(weeks[1].week_start, d(2026, 12, 20));
        assert_eq!(weeks[1].total_minutes, Minutes(0));
        assert_eq!(weeks[1].straight_time, Cents(2500));
    }

    #[test]
    fn minimum_wage_shortfall_table() {
        let cases = [
            ("$500 flat for 50h at $7.25", 50000, 3000, 725, 0),
            ("$300 flat for 50h at $7.25", 30000, 3000, 725, 6250),
            ("no hours, nothing owed", 0, 0, 725, 0),
        ];
        for (name, straight, minutes, min_rate, expect) in cases {
            let week = WeekResult {
                week_start: sunday(),
                total_minutes: Minutes(minutes),
                regular_minutes: Minutes(minutes),
                overtime_minutes: Minutes(0),
                straight_time: Cents(straight),
                regular_rate_per_hour: Cents(0),
                overtime_premium: Cents(0),
                explanation: vec![],
            };
            assert_eq!(
                minimum_wage_shortfall(&week, Cents(min_rate)),
                Cents(expect),
                "{name}"
            );
        }
    }

    #[test]
    fn div_round_is_half_away_from_zero() {
        let cases = [
            (5, 2, 3),
            (-5, 2, -3),
            (4, 3, 1),
            (-4, 3, -1),
            (5, 3, 2),
            (-5, 3, -2),
            (0, 7, 0),
            (10, -4, -3),
        ];
        for (n, dd, expect) in cases {
            assert_eq!(div_round(n, dd), expect, "{n}/{dd}");
        }
    }

    #[test]
    fn format_cents_table() {
        let cases = [
            (104000, "$1,040.00"),
            (-500, "-$5.00"),
            (0, "$0.00"),
            (5, "$0.05"),
            (123456789, "$1,234,567.89"),
            (100, "$1.00"),
            (1000, "$10.00"),
        ];
        for (c, expect) in cases {
            assert_eq!(format_cents(Cents(c)), expect, "{c}");
        }
    }

    #[test]
    fn format_minutes_table() {
        let cases = [
            (2700, "45h 00m"),
            (0, "0h 00m"),
            (-90, "-1h 30m"),
            (61, "1h 01m"),
        ];
        for (m, expect) in cases {
            assert_eq!(format_minutes(Minutes(m)), expect, "{m}");
        }
    }
}
