//! Pay schedules and pay periods (PRL-1, WP-301). Pure period math and validation; no I/O.
//! See docs/engineering/v0.3-v0.5-design.md (module `pay_periods`).
//!
//! Period rules:
//! - Weekly and biweekly periods are 7- and 14-day blocks aligned to the schedule's `anchor_start`
//!   (dates before the anchor work too).
//! - Semi-monthly periods are the 1st–15th and the 16th–end of each month (anchor ignored).
//! - Monthly periods are calendar months (anchor ignored).
use chrono::{Datelike, Duration, NaiveDate};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::Result;
use crate::validate::Validator;

/// How often a schedule pays.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Frequency {
    Weekly,
    Biweekly,
    SemiMonthly,
    Monthly,
}

impl Frequency {
    /// The stored and API spelling, e.g. "semi_monthly".
    pub fn as_str(self) -> &'static str {
        match self {
            Frequency::Weekly => "weekly",
            Frequency::Biweekly => "biweekly",
            Frequency::SemiMonthly => "semi_monthly",
            Frequency::Monthly => "monthly",
        }
    }

    /// Inverse of `as_str`.
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "weekly" => Frequency::Weekly,
            "biweekly" => Frequency::Biweekly,
            "semi_monthly" => Frequency::SemiMonthly,
            "monthly" => Frequency::Monthly,
            _ => return None,
        })
    }
}

/// Whether a period is still open for changes or locked by a pay run (WP-404).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PeriodStatus {
    Open,
    Closed,
}

impl PeriodStatus {
    /// The stored and API spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            PeriodStatus::Open => "open",
            PeriodStatus::Closed => "closed",
        }
    }

    /// Inverse of `as_str`.
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "open" => PeriodStatus::Open,
            "closed" => PeriodStatus::Closed,
            _ => return None,
        })
    }
}

/// The largest pay-day offset: pay date = period end + offset, at most 31 days later.
pub const MAX_PAY_DAY_OFFSET: i32 = 31;

/// A pay schedule for one legal employer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PaySchedule {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub legal_employer_id: Uuid,
    pub name: String,
    pub frequency: Frequency,
    /// First day of some real period. Weekly and biweekly periods repeat from here.
    pub anchor_start: NaiveDate,
    /// Pay date = period end + this many days (0..=31).
    pub pay_day_offset_days: i32,
    pub active: bool,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub updated_at: chrono::DateTime<chrono::Utc>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct NewPaySchedule {
    pub legal_employer_id: Uuid,
    pub name: String,
    pub frequency: Frequency,
    pub anchor_start: NaiveDate,
    pub pay_day_offset_days: i32,
}

/// Frequency, anchor and employer are fixed once created: changing them would shift periods that
/// already exist.
#[derive(Debug, Clone, Deserialize, Default)]
pub struct UpdatePaySchedule {
    pub name: Option<String>,
    pub pay_day_offset_days: Option<i32>,
    pub active: Option<bool>,
}

/// One pay period of a schedule. Unique per (schedule, start date).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PayPeriod {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub schedule_id: Uuid,
    pub start_date: NaiveDate,
    pub end_date: NaiveDate,
    pub pay_date: NaiveDate,
    pub status: PeriodStatus,
    pub created_at: chrono::DateTime<chrono::Utc>,
}

/// Number of days in the month `m` (1-12) of year `y`.
fn days_in_month(y: i32, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if NaiveDate::from_ymd_opt(y, 2, 29).is_some() => 29,
        2 => 28,
        _ => 30,
    }
}

/// `d` moved to day-of-month `day`. Every day used here (1, 15, 16, or the month's length) exists.
fn with_day(d: NaiveDate, day: u32) -> NaiveDate {
    d.with_day(day).unwrap_or(d)
}

/// `(start, end)` of a fixed-length block aligned to `anchor`, containing `d`.
fn block(anchor: NaiveDate, d: NaiveDate, len: i64) -> (NaiveDate, NaiveDate) {
    let k = (d - anchor).num_days().div_euclid(len);
    let start = anchor + Duration::days(k * len);
    (start, start + Duration::days(len - 1))
}

/// Pure: the period containing `d`, as `(start, end)` inclusive.
pub fn period_containing(f: Frequency, anchor: NaiveDate, d: NaiveDate) -> (NaiveDate, NaiveDate) {
    match f {
        Frequency::Weekly => block(anchor, d, 7),
        Frequency::Biweekly => block(anchor, d, 14),
        Frequency::SemiMonthly => {
            if d.day() <= 15 {
                (with_day(d, 1), with_day(d, 15))
            } else {
                let last = with_day(d, days_in_month(d.year(), d.month()));
                (with_day(d, 16), last)
            }
        }
        Frequency::Monthly => {
            let last = with_day(d, days_in_month(d.year(), d.month()));
            (with_day(d, 1), last)
        }
    }
}

/// Pure: the next `n` periods, starting with the one containing `from`.
pub fn periods_from(
    f: Frequency,
    anchor: NaiveDate,
    from: NaiveDate,
    n: usize,
) -> Vec<(NaiveDate, NaiveDate)> {
    let mut out = Vec::new();
    let mut cur = period_containing(f, anchor, from);
    for _ in 0..n {
        out.push(cur);
        cur = period_containing(f, anchor, cur.1 + Duration::days(1));
    }
    out
}

/// Pay date of a period that ends on `period_end`.
pub fn pay_date(period_end: NaiveDate, offset_days: i32) -> NaiveDate {
    period_end + Duration::days(i64::from(offset_days))
}

/// Schedule names are 1–100 characters; the pay-day offset is 0–31 days.
pub fn validate_new_pay_schedule(input: &NewPaySchedule) -> Result<()> {
    let mut v = Validator::new();
    v.required("name", &input.name, 100);
    v.check(
        (0..=MAX_PAY_DAY_OFFSET).contains(&input.pay_day_offset_days),
        "pay_day_offset_days",
        "must be between 0 and 31",
    );
    v.finish()
}

pub fn validate_update_pay_schedule(input: &UpdatePaySchedule) -> Result<()> {
    let mut v = Validator::new();
    if let Some(name) = &input.name {
        v.required("name", name, 100);
    }
    if let Some(offset) = input.pay_day_offset_days {
        v.check(
            (0..=MAX_PAY_DAY_OFFSET).contains(&offset),
            "pay_day_offset_days",
            "must be between 0 and 31",
        );
    }
    v.finish()
}

/// Periods may be generated up to five years past `today`.
pub fn validate_through(through: NaiveDate, today: NaiveDate) -> Result<()> {
    let mut v = Validator::new();
    v.check(
        through <= today + Duration::days(5 * 366),
        "through",
        "must be within five years from today",
    );
    v.finish()
}

/// A listing window must run forward and span at most 366 days.
pub fn validate_period_range(from: NaiveDate, to: NaiveDate) -> Result<()> {
    let mut v = Validator::new();
    v.check(from <= to, "from", "must be on or before 'to'");
    v.check(
        (to - from).num_days() <= 366,
        "to",
        "must be within 366 days of 'from'",
    );
    v.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Error;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    /// A Sunday, used as the weekly anchor.
    fn anchor() -> NaiveDate {
        d(2026, 1, 4)
    }

    #[test]
    fn weekly_blocks_align_to_anchor_including_before_it() {
        let cases = [
            (d(2026, 1, 4), (d(2026, 1, 4), d(2026, 1, 10))),
            (d(2026, 1, 10), (d(2026, 1, 4), d(2026, 1, 10))),
            (d(2026, 1, 11), (d(2026, 1, 11), d(2026, 1, 17))),
            (d(2025, 12, 31), (d(2025, 12, 28), d(2026, 1, 3))),
            (d(2025, 12, 28), (d(2025, 12, 28), d(2026, 1, 3))),
        ];
        for (date, expected) in cases {
            assert_eq!(
                period_containing(Frequency::Weekly, anchor(), date),
                expected,
                "{date}"
            );
        }
    }

    #[test]
    fn biweekly_blocks_align_to_anchor_including_before_it() {
        let cases = [
            (d(2026, 1, 17), (d(2026, 1, 4), d(2026, 1, 17))),
            (d(2026, 1, 18), (d(2026, 1, 18), d(2026, 1, 31))),
            (d(2025, 12, 31), (d(2025, 12, 21), d(2026, 1, 3))),
        ];
        for (date, expected) in cases {
            assert_eq!(
                period_containing(Frequency::Biweekly, anchor(), date),
                expected,
                "{date}"
            );
        }
    }

    #[test]
    fn semi_monthly_splits_the_month_including_february() {
        let cases = [
            (d(2026, 2, 1), (d(2026, 2, 1), d(2026, 2, 15))),
            (d(2026, 2, 15), (d(2026, 2, 1), d(2026, 2, 15))),
            (d(2026, 2, 16), (d(2026, 2, 16), d(2026, 2, 28))),
            (d(2028, 2, 16), (d(2028, 2, 16), d(2028, 2, 29))),
            (d(2026, 12, 1), (d(2026, 12, 1), d(2026, 12, 15))),
            (d(2026, 12, 31), (d(2026, 12, 16), d(2026, 12, 31))),
        ];
        for (date, expected) in cases {
            // The anchor is ignored for semi-monthly schedules.
            assert_eq!(
                period_containing(Frequency::SemiMonthly, d(1999, 3, 3), date),
                expected,
                "{date}"
            );
        }
    }

    #[test]
    fn monthly_is_the_calendar_month() {
        let cases = [
            (d(2026, 12, 6), (d(2026, 12, 1), d(2026, 12, 31))),
            (d(2026, 2, 10), (d(2026, 2, 1), d(2026, 2, 28))),
            (d(2028, 2, 10), (d(2028, 2, 1), d(2028, 2, 29))),
            (d(2026, 4, 30), (d(2026, 4, 1), d(2026, 4, 30))),
        ];
        for (date, expected) in cases {
            assert_eq!(
                period_containing(Frequency::Monthly, anchor(), date),
                expected,
                "{date}"
            );
        }
    }

    #[test]
    fn periods_from_walks_forward_across_year_end() {
        assert_eq!(
            periods_from(Frequency::Biweekly, anchor(), d(2026, 1, 17), 3),
            vec![
                (d(2026, 1, 4), d(2026, 1, 17)),
                (d(2026, 1, 18), d(2026, 1, 31)),
                (d(2026, 2, 1), d(2026, 2, 14)),
            ]
        );
        assert_eq!(
            periods_from(Frequency::SemiMonthly, anchor(), d(2026, 12, 20), 3),
            vec![
                (d(2026, 12, 16), d(2026, 12, 31)),
                (d(2027, 1, 1), d(2027, 1, 15)),
                (d(2027, 1, 16), d(2027, 1, 31)),
            ]
        );
        assert!(periods_from(Frequency::Monthly, anchor(), d(2026, 1, 1), 0).is_empty());
    }

    #[test]
    fn pay_date_is_period_end_plus_offset() {
        assert_eq!(pay_date(d(2026, 1, 17), 5), d(2026, 1, 22));
        assert_eq!(pay_date(d(2026, 1, 31), 0), d(2026, 1, 31));
        assert_eq!(pay_date(d(2026, 1, 31), 31), d(2026, 3, 3));
    }

    #[test]
    fn frequency_and_status_round_trip() {
        for f in [
            Frequency::Weekly,
            Frequency::Biweekly,
            Frequency::SemiMonthly,
            Frequency::Monthly,
        ] {
            assert_eq!(Frequency::parse(f.as_str()), Some(f));
        }
        assert_eq!(Frequency::parse("daily"), None);
        assert_eq!(PeriodStatus::parse("closed"), Some(PeriodStatus::Closed));
        assert_eq!(PeriodStatus::parse("locked"), None);
    }

    fn new_schedule(name: &str, offset: i32) -> NewPaySchedule {
        NewPaySchedule {
            legal_employer_id: Uuid::nil(),
            name: name.into(),
            frequency: Frequency::Weekly,
            anchor_start: anchor(),
            pay_day_offset_days: offset,
        }
    }

    fn fields(r: Result<()>) -> Vec<String> {
        match r {
            Err(Error::Validation(errs)) => errs.into_iter().map(|e| e.field).collect(),
            Ok(()) => vec![],
            Err(e) => panic!("unexpected error {e:?}"),
        }
    }

    #[test]
    fn schedule_validation_table() {
        let cases: Vec<(NewPaySchedule, Vec<&str>)> = vec![
            (new_schedule("Weekly crew", 5), vec![]),
            (new_schedule("Edge", 0), vec![]),
            (new_schedule("Edge", 31), vec![]),
            (new_schedule(" ", 5), vec!["name"]),
            (new_schedule(&"x".repeat(101), 5), vec!["name"]),
            (new_schedule("Late", 32), vec!["pay_day_offset_days"]),
            (new_schedule("Early", -1), vec!["pay_day_offset_days"]),
        ];
        for (input, expected) in cases {
            assert_eq!(
                fields(validate_new_pay_schedule(&input)),
                expected,
                "{input:?}"
            );
        }
    }

    #[test]
    fn update_validation_only_checks_present_fields() {
        assert!(validate_update_pay_schedule(&UpdatePaySchedule::default()).is_ok());
        let bad = UpdatePaySchedule {
            name: Some("".into()),
            pay_day_offset_days: Some(40),
            active: Some(false),
        };
        assert_eq!(
            fields(validate_update_pay_schedule(&bad)),
            ["name", "pay_day_offset_days"]
        );
    }

    #[test]
    fn through_and_range_bounds() {
        let today = d(2026, 12, 6);
        assert!(validate_through(d(2027, 12, 31), today).is_ok());
        assert_eq!(fields(validate_through(d(2040, 1, 1), today)), ["through"]);
        assert!(validate_period_range(d(2026, 1, 1), d(2026, 12, 31)).is_ok());
        assert_eq!(
            fields(validate_period_range(d(2026, 2, 1), d(2026, 1, 1))),
            ["from"]
        );
        assert_eq!(
            fields(validate_period_range(d(2025, 1, 1), d(2026, 12, 31))),
            ["to"]
        );
    }
}
