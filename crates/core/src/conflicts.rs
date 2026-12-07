//! Scheduling conflict checks and minor-worker limits (SCH-8, SCH-15, WP-304).
//!
//! Pure rules only: the caller gathers the candidate's facts (other shifts, time off, age, state) and
//! `check` returns warnings. `Block` warnings refuse the assignment; `Warn` warnings are returned to the
//! manager. See `docs/engineering/v0.3-v0.5-design.md` (module `conflicts`).
//!
//! Minor rules follow federal FLSA child labor rules (29 CFR 570.35) for ages 14–15, and Florida Stat.
//! 450.081 for ages 16–17 when the work location is in Florida. A school day is Monday–Friday outside
//! June 1 – August 15; the check says so in its message so the manager can confirm the school calendar.
use chrono::{
    DateTime, Datelike, Duration, NaiveDate, NaiveDateTime, NaiveTime, Timelike, Utc, Weekday,
};
use serde::{Deserialize, Serialize};

use crate::time::{local_date, minutes_between, workweek};
use crate::workers::{FlsaStatus, WorkerType};

/// Overtime threshold for one workweek, in minutes (40 hours).
pub const OVERTIME_WEEK_MINUTES: i64 = 40 * 60;
/// Minimum rest between two shifts before a warning, in hours.
pub const MIN_REST_HOURS: i64 = 8;

/// Whether a finding stops the assignment or is only shown to the manager.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Block,
    Warn,
}

/// What a finding is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConflictKind {
    /// Overlaps another assigned shift.
    DoubleBooked,
    /// Less than 8 hours between this shift and another.
    TooLittleRest,
    /// Projected week over 40 hours for a non-exempt employee.
    ProjectedOvertime,
    /// Approved time off overlaps the shift.
    TimeOff,
    /// Hours or age limit for a minor (also used for "under 14").
    MinorHours,
    /// Start or end outside the hours a minor may work.
    MinorTimeOfDay,
    /// Reminder that the shift falls on an assumed school day.
    MinorSchoolDay,
}

/// One finding from `check`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConflictWarning {
    pub kind: ConflictKind,
    pub severity: Severity,
    pub message: String,
}

/// The facts `check` needs about one prospective assignment. The store fills these in.
#[derive(Debug, Clone)]
pub struct Candidate {
    /// Start and end of the shift, UTC.
    pub shift: (DateTime<Utc>, DateTime<Utc>),
    /// IANA time zone of the work location.
    pub tz: String,
    pub worker_type: WorkerType,
    pub flsa: Option<FlsaStatus>,
    /// Age in whole years on the shift's work date. `None` when the date of birth is not recorded.
    pub age_years: Option<u32>,
    /// Two-letter state code of the work location (e.g. "FL").
    pub state: String,
    /// Other assigned shifts of the same worker (not cancelled), UTC start and end.
    pub other_shifts: Vec<(DateTime<Utc>, DateTime<Utc>)>,
    /// Approved time off as inclusive date ranges.
    pub time_off: Vec<(NaiveDate, NaiveDate)>,
}

/// True when any warning blocks the assignment.
pub fn has_block(warnings: &[ConflictWarning]) -> bool {
    warnings.iter().any(|w| w.severity == Severity::Block)
}

fn warn(kind: ConflictKind, severity: Severity, message: &str) -> ConflictWarning {
    ConflictWarning {
        kind,
        severity,
        message: message.to_string(),
    }
}

/// The local wall-clock time of `ts` in `tz`. Unknown zone → UTC.
fn local_naive(ts: DateTime<Utc>, tz: &str) -> NaiveDateTime {
    match tz.parse::<chrono_tz::Tz>() {
        Ok(zone) => ts.with_timezone(&zone).naive_local(),
        Err(_) => ts.naive_utc(),
    }
}

/// Minutes after local midnight; an end on a later date counts as the end of the work date.
fn minute_of_day(local: NaiveDateTime, work_date: NaiveDate) -> i64 {
    if local.date() != work_date {
        return 24 * 60;
    }
    let t: NaiveTime = local.time();
    i64::from(t.hour()) * 60 + i64::from(t.minute())
}

/// Labor Day (first Monday of September).
fn labor_day(year: i32) -> Option<NaiveDate> {
    let mut d = NaiveDate::from_ymd_opt(year, 9, 1)?;
    while d.weekday() != Weekday::Mon {
        d = d.succ_opt()?;
    }
    Some(d)
}

/// June 1 through Labor Day: the extended evening window for minors aged 14–15.
fn extended_hours(d: NaiveDate) -> bool {
    match d.month() {
        6..=8 => true,
        9 => labor_day(d.year()).is_some_and(|ld| d <= ld),
        _ => false,
    }
}

/// A school day for v0.3: Monday–Friday outside June 1 – August 15.
fn school_day(d: NaiveDate) -> bool {
    let weekday = matches!(
        d.weekday(),
        Weekday::Mon | Weekday::Tue | Weekday::Wed | Weekday::Thu | Weekday::Fri
    );
    let summer = match d.month() {
        6 | 7 => true,
        8 => d.day() <= 15,
        _ => false,
    };
    weekday && !summer
}

/// Age on `on` from a date of birth. Shared by the store so core never sees the date of birth.
pub fn age_on(dob: NaiveDate, on: NaiveDate) -> u32 {
    let mut years = on.year() - dob.year();
    if (on.month(), on.day()) < (dob.month(), dob.day()) {
        years -= 1;
    }
    u32::try_from(years.max(0)).unwrap_or(0)
}

/// Runs every conflict and minor-worker rule for one candidate assignment.
pub fn check(c: &Candidate) -> Vec<ConflictWarning> {
    let mut out = Vec::new();
    let (start, end) = c.shift;
    let tz = c.tz.as_str();
    let work_date = local_date(start, tz);
    let last_date = local_date(end, tz);
    let ws = workweek(work_date);
    let in_week = |d: NaiveDate| d >= ws.0 && d <= ws.1;
    let mins = minutes_between(start, end).0;

    // Double booking and rest.
    if c.other_shifts.iter().any(|(s, e)| start < *e && *s < end) {
        out.push(warn(
            ConflictKind::DoubleBooked,
            Severity::Block,
            "worker is already assigned to an overlapping shift",
        ));
    }
    let rest = Duration::hours(MIN_REST_HOURS);
    let too_close = c.other_shifts.iter().any(|(s, e)| {
        let gap = if *e <= start {
            start - *e
        } else if end <= *s {
            *s - end
        } else {
            return false;
        };
        gap < rest
    });
    if too_close {
        out.push(warn(
            ConflictKind::TooLittleRest,
            Severity::Warn,
            "less than 8 hours of rest between this shift and another shift",
        ));
    }

    // Time off.
    if c.time_off
        .iter()
        .any(|(a, b)| *a <= last_date && work_date <= *b)
    {
        out.push(warn(
            ConflictKind::TimeOff,
            Severity::Block,
            "worker has approved time off on this shift",
        ));
    }

    // Projected overtime: employees only, non-exempt only.
    if c.worker_type == WorkerType::Employee && c.flsa == Some(FlsaStatus::NonExempt) {
        let week: i64 = c
            .other_shifts
            .iter()
            .filter(|(s, _)| in_week(local_date(*s, tz)))
            .map(|(s, e)| minutes_between(*s, *e).0)
            .sum::<i64>()
            + if in_week(work_date) { mins } else { 0 };
        if week > OVERTIME_WEEK_MINUTES {
            out.push(warn(
                ConflictKind::ProjectedOvertime,
                Severity::Warn,
                "this shift takes the workweek over 40 hours for a non-exempt employee",
            ));
        }
    }

    // Minors.
    if let Some(age) = c.age_years.filter(|a| *a <= 17) {
        if age < 14 {
            out.push(warn(
                ConflictKind::MinorHours,
                Severity::Block,
                "worker is under 14 and cannot be scheduled",
            ));
        } else {
            let day_total: i64 = c
                .other_shifts
                .iter()
                .filter(|(s, _)| local_date(*s, tz) == work_date)
                .map(|(s, e)| minutes_between(*s, *e).0)
                .sum::<i64>()
                + mins;
            let week_total: i64 = c
                .other_shifts
                .iter()
                .filter(|(s, _)| in_week(local_date(*s, tz)))
                .map(|(s, e)| minutes_between(*s, *e).0)
                .sum::<i64>()
                + if in_week(work_date) { mins } else { 0 };
            let school = school_day(work_date);
            let school_week = (1..=5).any(|i| {
                ws.0.checked_add_signed(Duration::days(i))
                    .is_some_and(school_day)
            });
            let start_min = minute_of_day(local_naive(start, tz), work_date);
            let end_min = minute_of_day(local_naive(end, tz), work_date);

            if age <= 15 {
                let day_cap = if school { 180 } else { 480 };
                if day_total > day_cap {
                    out.push(warn(
                        ConflictKind::MinorHours,
                        Severity::Block,
                        if school {
                            "ages 14-15 may work at most 3 hours on a school day"
                        } else {
                            "ages 14-15 may work at most 8 hours on a non-school day"
                        },
                    ));
                }
                let week_cap = if school_week { 18 * 60 } else { 40 * 60 };
                if week_total > week_cap {
                    out.push(warn(
                        ConflictKind::MinorHours,
                        Severity::Block,
                        if school_week {
                            "ages 14-15 may work at most 18 hours in a school week"
                        } else {
                            "ages 14-15 may work at most 40 hours in a non-school week"
                        },
                    ));
                }
                let evening = if extended_hours(work_date) {
                    21 * 60
                } else {
                    19 * 60
                };
                if start_min < 7 * 60 || end_min > evening {
                    out.push(warn(
                        ConflictKind::MinorTimeOfDay,
                        Severity::Block,
                        if extended_hours(work_date) {
                            "ages 14-15 may work only 7 am to 9 pm between June 1 and Labor Day"
                        } else {
                            "ages 14-15 may work only 7 am to 7 pm"
                        },
                    ));
                }
            } else {
                // Ages 16–17: Florida rules apply in Florida only.
                if c.state.eq_ignore_ascii_case("FL") {
                    if start_min < 6 * 60 + 30 {
                        out.push(warn(
                            ConflictKind::MinorTimeOfDay,
                            Severity::Block,
                            "ages 16-17 may not start work before 6:30 am in Florida",
                        ));
                    }
                    let next_school = work_date.succ_opt().is_some_and(school_day);
                    if next_school && end_min > 23 * 60 {
                        out.push(warn(
                            ConflictKind::MinorTimeOfDay,
                            Severity::Block,
                            "ages 16-17 may not work after 11 pm before a school day in Florida",
                        ));
                    }
                    if school && day_total > 8 * 60 {
                        out.push(warn(
                            ConflictKind::MinorHours,
                            Severity::Block,
                            "ages 16-17 may work at most 8 hours on a school day in Florida",
                        ));
                    }
                    if school_week && week_total > 30 * 60 {
                        out.push(warn(
                            ConflictKind::MinorHours,
                            Severity::Block,
                            "ages 16-17 may work at most 30 hours in a school week in Florida",
                        ));
                    }
                }
            }

            if school {
                out.push(warn(
                    ConflictKind::MinorSchoolDay,
                    Severity::Warn,
                    "minor on an assumed school day (Monday-Friday outside June 1 - August 15); confirm the school calendar",
                ));
            }
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    /// UTC instant `h:mi` after midnight UTC on the given date. `h` may run past 24.
    fn at(y: i32, mo: u32, d: u32, h: u32, mi: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(y, mo, d, 0, 0, 0).unwrap()
            + Duration::minutes(i64::from(h) * 60 + i64::from(mi))
    }

    fn base(shift: (DateTime<Utc>, DateTime<Utc>)) -> Candidate {
        Candidate {
            shift,
            tz: "America/New_York".into(),
            worker_type: WorkerType::Employee,
            flsa: Some(FlsaStatus::Exempt),
            age_years: None,
            state: "GA".into(),
            other_shifts: vec![],
            time_off: vec![],
        }
    }

    /// Local times in America/New_York are UTC-4 in summer (EDT) and UTC-5 in winter (EST).
    fn local_shift(
        date: (i32, u32, u32),
        from: (u32, u32),
        to: (u32, u32),
    ) -> (DateTime<Utc>, DateTime<Utc>) {
        let (y, mo, d) = date;
        let offset = if (4..=10).contains(&mo) { 4 } else { 5 };
        let s = at(y, mo, d, from.0 + offset, from.1);
        let e = at(y, mo, d, to.0 + offset, to.1);
        (s, e)
    }

    fn kinds(ws: &[ConflictWarning]) -> Vec<(ConflictKind, Severity)> {
        ws.iter().map(|w| (w.kind, w.severity)).collect()
    }

    fn blocks(ws: &[ConflictWarning]) -> Vec<ConflictKind> {
        ws.iter()
            .filter(|w| w.severity == Severity::Block)
            .map(|w| w.kind)
            .collect()
    }

    #[test]
    fn overlapping_shift_blocks_as_double_booked() {
        let s = local_shift((2026, 12, 7), (9, 0), (13, 0));
        let mut c = base(local_shift((2026, 12, 7), (12, 0), (16, 0)));
        c.other_shifts = vec![s];
        assert_eq!(blocks(&check(&c)), vec![ConflictKind::DoubleBooked]);
    }

    #[test]
    fn short_rest_warns_and_long_rest_does_not() {
        let prev = local_shift((2026, 12, 7), (8, 0), (16, 0));
        // 16:00 to 23:00 is 7 hours of rest, under the 8 hour minimum.
        let mut close = base(local_shift((2026, 12, 7), (23, 0), (23, 30)));
        close.other_shifts = vec![prev];
        assert_eq!(
            kinds(&check(&close)),
            vec![(ConflictKind::TooLittleRest, Severity::Warn)]
        );
        let mut far = base(local_shift((2026, 12, 8), (1, 0), (9, 0)));
        // 16:00 to 01:00 is 9 hours of rest.
        far.other_shifts = vec![prev];
        assert!(check(&far).is_empty());
    }

    #[test]
    fn projected_overtime_warns_for_non_exempt_employees_only() {
        // Four 10-hour shifts Sun 2026-12-06 .. Wed; the fifth takes the week past 40 hours.
        let others: Vec<_> = (6..=9)
            .map(|d| local_shift((2026, 12, d), (8, 0), (18, 0)))
            .collect();
        let fifth = local_shift((2026, 12, 10), (8, 0), (18, 0));
        let mut c = base(fifth);
        c.flsa = Some(FlsaStatus::NonExempt);
        c.other_shifts = others.clone();
        assert_eq!(
            kinds(&check(&c)),
            vec![(ConflictKind::ProjectedOvertime, Severity::Warn)]
        );
        c.flsa = Some(FlsaStatus::Exempt);
        assert!(check(&c).is_empty());
        c.flsa = Some(FlsaStatus::NonExempt);
        c.worker_type = WorkerType::Contractor;
        assert!(check(&c).is_empty());
        // Three 10-hour shifts (30 h) plus 4 h stays under 40 hours.
        let mut under = base(local_shift((2026, 12, 10), (8, 0), (12, 0)));
        under.flsa = Some(FlsaStatus::NonExempt);
        under.other_shifts = others[..3].to_vec();
        assert!(check(&under).is_empty());
    }

    #[test]
    fn time_off_blocks() {
        let mut c = base(local_shift((2026, 12, 7), (9, 0), (17, 0)));
        c.time_off = vec![(
            NaiveDate::from_ymd_opt(2026, 12, 6).unwrap(),
            NaiveDate::from_ymd_opt(2026, 12, 7).unwrap(),
        )];
        assert_eq!(blocks(&check(&c)), vec![ConflictKind::TimeOff]);
        c.time_off = vec![(
            NaiveDate::from_ymd_opt(2026, 12, 8).unwrap(),
            NaiveDate::from_ymd_opt(2026, 12, 9).unwrap(),
        )];
        assert!(check(&c).is_empty());
    }

    #[test]
    fn fifteen_year_old_four_hour_school_day_blocks() {
        // Tuesday in December is a school day: 4 h exceeds the 3 h cap.
        let mut c = base(local_shift((2026, 12, 8), (15, 0), (19, 0)));
        c.age_years = Some(15);
        let ws = check(&c);
        assert_eq!(blocks(&ws), vec![ConflictKind::MinorHours]);
        assert!(ws.iter().any(|w| w.kind == ConflictKind::MinorSchoolDay));
    }

    #[test]
    fn fifteen_year_old_evening_depends_on_season() {
        // 8 pm on a Wednesday. October: past the 7 pm limit. July (summer, Sat): within 9 pm.
        let mut oct = base(local_shift((2026, 10, 14), (16, 0), (20, 0)));
        oct.age_years = Some(15);
        assert!(blocks(&check(&oct)).contains(&ConflictKind::MinorTimeOfDay));

        let mut jul = base(local_shift((2026, 7, 11), (16, 0), (20, 0)));
        jul.age_years = Some(15);
        assert!(!blocks(&check(&jul)).contains(&ConflictKind::MinorTimeOfDay));
    }

    #[test]
    fn seventeen_year_old_in_florida_midnight_before_school_day_blocks() {
        // Shift ends at midnight on a Monday; Tuesday is a school day.
        let mut c = base(local_shift((2026, 12, 7), (17, 0), (23, 0)));
        c.state = "FL".into();
        c.age_years = Some(17);
        let mut overnight = base((
            local_shift((2026, 12, 7), (17, 0), (23, 0)).0,
            local_shift((2026, 12, 8), (0, 0), (0, 0)).0,
        ));
        overnight.state = "FL".into();
        overnight.age_years = Some(17);
        assert!(blocks(&check(&overnight)).contains(&ConflictKind::MinorTimeOfDay));
        // Same shift outside Florida: no Florida rule.
        overnight.state = "GA".into();
        assert!(!blocks(&check(&overnight)).contains(&ConflictKind::MinorTimeOfDay));
        // Shift ending 10:30 pm before a school day is fine.
        c.shift = local_shift((2026, 12, 7), (17, 0), (22, 30));
        assert!(!blocks(&check(&c)).contains(&ConflictKind::MinorTimeOfDay));
    }

    #[test]
    fn florida_sixteen_year_old_daily_cap_on_school_day() {
        // Wednesday school day: 8 h is allowed, 9 h is not.
        let mut eight = base(local_shift((2026, 12, 9), (6, 30), (14, 30)));
        eight.state = "FL".into();
        eight.age_years = Some(16);
        assert!(!blocks(&check(&eight)).contains(&ConflictKind::MinorHours));
        let mut nine = base(local_shift((2026, 12, 9), (6, 30), (15, 30)));
        nine.state = "FL".into();
        nine.age_years = Some(16);
        assert!(blocks(&check(&nine)).contains(&ConflictKind::MinorHours));
    }

    #[test]
    fn florida_sixteen_year_old_starting_before_630_blocks() {
        let mut c = base(local_shift((2026, 12, 9), (6, 0), (10, 0)));
        c.state = "FL".into();
        c.age_years = Some(16);
        assert!(blocks(&check(&c)).contains(&ConflictKind::MinorTimeOfDay));
    }

    #[test]
    fn under_fourteen_blocks() {
        let mut c = base(local_shift((2026, 7, 11), (9, 0), (10, 0)));
        c.age_years = Some(13);
        assert_eq!(blocks(&check(&c)), vec![ConflictKind::MinorHours]);
    }

    #[test]
    fn adults_have_no_minor_rules() {
        let mut c = base(local_shift((2026, 12, 8), (5, 0), (23, 0)));
        c.age_years = Some(18);
        c.state = "FL".into();
        assert!(check(&c).is_empty());
    }

    #[test]
    fn age_on_counts_completed_years() {
        let dob = NaiveDate::from_ymd_opt(2011, 6, 15).unwrap();
        assert_eq!(
            age_on(dob, NaiveDate::from_ymd_opt(2026, 6, 14).unwrap()),
            14
        );
        assert_eq!(
            age_on(dob, NaiveDate::from_ymd_opt(2026, 6, 15).unwrap()),
            15
        );
        assert_eq!(age_on(dob, NaiveDate::from_ymd_opt(2010, 1, 1).unwrap()), 0);
    }

    #[test]
    fn labor_day_is_first_monday_of_september() {
        assert_eq!(labor_day(2026), NaiveDate::from_ymd_opt(2026, 9, 7));
        assert_eq!(labor_day(2027), NaiveDate::from_ymd_opt(2027, 9, 6));
    }

    #[test]
    fn has_block_detects_blocking_warnings() {
        let warn_only = vec![warn(ConflictKind::TooLittleRest, Severity::Warn, "x")];
        assert!(!has_block(&warn_only));
        let mixed = vec![warn(ConflictKind::TimeOff, Severity::Block, "x")];
        assert!(has_block(&mixed));
    }
}
