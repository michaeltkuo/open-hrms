//! WP-305: time clock and time entries (TIME-1, TIME-2, TIME-3, TIME-6). See `v0.3-v0.5-design.md`.
//!
//! Pure rules only: worked minutes, exception detection and input validation. Storage lives in
//! `hrms_store::time_entries`.
use chrono::{DateTime, Duration, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::Result;
use crate::serde_util::double_option;
use crate::time::{Minutes, minutes_between};
use crate::validate::Validator;

/// An open entry older than this is a missed clock-out.
pub const MISSED_PUNCH_AFTER: Duration = Duration::hours(16);
/// A closed entry spanning more than this is a long shift.
pub const LONG_SHIFT_AFTER: Duration = Duration::hours(16);
/// How far an entry may start or end from its scheduled shift before it is flagged.
pub const SCHEDULE_TOLERANCE: Duration = Duration::minutes(30);
/// Longest allowed free text on an entry.
pub const MAX_NOTES: usize = 1000;
/// Longest allowed reason for a manual change or void.
pub const MAX_REASON: usize = 500;
/// Most breaks on one entry.
pub const MAX_BREAKS: usize = 20;

/// Where an entry came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntrySource {
    Clock,
    Manual,
    Import,
}

impl EntrySource {
    pub fn as_str(self) -> &'static str {
        match self {
            EntrySource::Clock => "clock",
            EntrySource::Manual => "manual",
            EntrySource::Import => "import",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "clock" => EntrySource::Clock,
            "manual" => EntrySource::Manual,
            "import" => EntrySource::Import,
            _ => return None,
        })
    }
}

/// A meal or rest break inside an entry. Unpaid breaks are subtracted from worked time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Break {
    pub start: DateTime<Utc>,
    /// `None` while the break is running.
    pub end: Option<DateTime<Utc>>,
    pub paid: bool,
}

/// One period of work by one worker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimeEntry {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub worker_id: Uuid,
    /// Job role worked. Must exist in the organization.
    pub role_id: Uuid,
    pub location_id: Option<Uuid>,
    /// A plain id: shifts belong to WP-302, so there is no foreign key.
    pub shift_id: Option<Uuid>,
    pub clock_in: DateTime<Utc>,
    /// `None` while the worker is clocked in.
    pub clock_out: Option<DateTime<Utc>>,
    pub breaks: Vec<Break>,
    pub source: EntrySource,
    pub notes: Option<String>,
    /// Local calendar date of `clock_in` in the location's time zone (or the worker's home location).
    pub work_date: NaiveDate,
    /// Set when the pay run that includes it is locked (WP-404 via `timesheets::lock_in_tx`). Locked entries cannot be changed.
    pub locked: bool,
    /// Voided entries stay for history but count for nothing.
    pub voided: bool,
    pub created_by: Uuid,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// One saved change to an entry: the full before and after state, with the reason.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntryRevision {
    pub id: Uuid,
    pub entry_id: Uuid,
    pub changed_by: Uuid,
    pub reason: String,
    pub before: TimeEntry,
    pub after: TimeEntry,
    pub at: DateTime<Utc>,
}

/// A rule an entry may break. Exceptions are flags for review; they never block saving.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Exception {
    /// Still open more than 16 hours after clock-in.
    MissedPunch,
    /// Overlaps another entry for the same worker.
    Overlap,
    /// Spans more than 16 hours from clock-in to clock-out.
    LongShift,
    /// Starts or ends more than 30 minutes away from the scheduled shift.
    FarFromSchedule,
    /// No scheduled shift is linked (or the shift could not be found).
    Unscheduled,
}

/// An entry with its computed hours and exceptions. What the list and detail endpoints return.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EntryView {
    pub entry: TimeEntry,
    pub worked_minutes: Option<Minutes>,
    pub exceptions: Vec<Exception>,
}

/// `POST /me/clock/in`. The worker is the signed-in person.
#[derive(Debug, Clone, Deserialize)]
pub struct ClockIn {
    pub role_id: Uuid,
    #[serde(default)]
    pub shift_id: Option<Uuid>,
    /// Defaults to the worker's home location.
    #[serde(default)]
    pub location_id: Option<Uuid>,
}

/// `POST /me/clock/break/start`.
#[derive(Debug, Clone, Copy, Default, Deserialize)]
pub struct StartBreak {
    #[serde(default)]
    pub paid: bool,
}

/// `POST /time-entries`: a manual entry, with the reason it was added.
#[derive(Debug, Clone, Deserialize)]
pub struct NewTimeEntry {
    pub worker_id: Uuid,
    pub role_id: Uuid,
    #[serde(default)]
    pub location_id: Option<Uuid>,
    #[serde(default)]
    pub shift_id: Option<Uuid>,
    pub clock_in: DateTime<Utc>,
    pub clock_out: DateTime<Utc>,
    #[serde(default)]
    pub breaks: Vec<Break>,
    #[serde(default)]
    pub notes: Option<String>,
    pub reason: String,
}

/// `PATCH /time-entries/{id}`. Absent fields are unchanged. Nullable fields are `Option<Option<T>>`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct UpdateTimeEntry {
    pub clock_in: Option<DateTime<Utc>>,
    #[serde(default, deserialize_with = "double_option")]
    pub clock_out: Option<Option<DateTime<Utc>>>,
    pub breaks: Option<Vec<Break>>,
    pub role_id: Option<Uuid>,
    #[serde(default, deserialize_with = "double_option")]
    pub location_id: Option<Option<Uuid>>,
    #[serde(default, deserialize_with = "double_option")]
    pub shift_id: Option<Option<Uuid>>,
    #[serde(default, deserialize_with = "double_option")]
    pub notes: Option<Option<String>>,
}

/// Paid minutes: `(clock_out − clock_in)` minus unpaid breaks. A break still running counts up to
/// `clock_out`. Open entries have no worked minutes yet (`None`).
pub fn worked_minutes(e: &TimeEntry) -> Option<Minutes> {
    let out = e.clock_out?;
    let gross = minutes_between(e.clock_in, out);
    let unpaid: Minutes = e
        .breaks
        .iter()
        .filter(|b| !b.paid)
        .map(|b| minutes_between(b.start, b.end.unwrap_or(out)))
        .sum();
    Some(gross - unpaid)
}

/// Exceptions for one entry. `others` are the worker's other entries (voided ones are ignored).
/// `shift` is the scheduled `(start, end)` when a shift is linked and found. `now` closes open
/// intervals for the overlap check. Voided entries have no exceptions.
pub fn exceptions(
    e: &TimeEntry,
    others: &[TimeEntry],
    shift: Option<(DateTime<Utc>, DateTime<Utc>)>,
    now: DateTime<Utc>,
) -> Vec<Exception> {
    if e.voided {
        return Vec::new();
    }
    let mut out = Vec::new();
    let end = e.clock_out.unwrap_or(now);

    match e.clock_out {
        None if now - e.clock_in > MISSED_PUNCH_AFTER => out.push(Exception::MissedPunch),
        Some(o) if o - e.clock_in > LONG_SHIFT_AFTER => out.push(Exception::LongShift),
        _ => {}
    }

    let overlaps = others.iter().any(|o| {
        o.id != e.id && !o.voided && {
            let o_end = o.clock_out.unwrap_or(now);
            e.clock_in < o_end && o.clock_in < end
        }
    });
    if overlaps {
        out.push(Exception::Overlap);
    }

    match shift {
        None => out.push(Exception::Unscheduled),
        Some((start, finish)) => {
            let late_or_early_start = (e.clock_in - start).abs() > SCHEDULE_TOLERANCE;
            let off_end = e
                .clock_out
                .is_some_and(|o| (o - finish).abs() > SCHEDULE_TOLERANCE);
            if late_or_early_start || off_end {
                out.push(Exception::FarFromSchedule);
            }
        }
    }
    out
}

/// Breaks must sit inside the entry, be ordered and not overlap. Only the last break may be running,
/// and only while the entry is open.
pub fn validate_entry_times(
    clock_in: DateTime<Utc>,
    clock_out: Option<DateTime<Utc>>,
    breaks: &[Break],
) -> Result<()> {
    let mut v = Validator::new();
    if let Some(o) = clock_out {
        v.check(o >= clock_in, "clock_out", "must not be before clock_in");
    }
    v.check(breaks.len() <= MAX_BREAKS, "breaks", "has too many breaks");
    let mut previous_end: Option<DateTime<Utc>> = None;
    for (i, b) in breaks.iter().enumerate() {
        let field = format!("breaks[{i}]");
        v.check(b.start >= clock_in, &field, "must start after clock_in");
        if let Some(o) = clock_out {
            v.check(b.start <= o, &field, "must start before clock_out");
        }
        match b.end {
            Some(end) => {
                v.check(end > b.start, &field, "must end after it starts");
                if let Some(o) = clock_out {
                    v.check(end <= o, &field, "must end before clock_out");
                }
            }
            None => {
                v.check(
                    clock_out.is_none() && i + 1 == breaks.len(),
                    &field,
                    "is still running; only an open entry's last break may be running",
                );
            }
        }
        if let Some(prev) = previous_end {
            v.check(b.start >= prev, &field, "overlaps the previous break");
        }
        previous_end = b.end.or(previous_end);
    }
    v.finish()
}

/// A reason is required for every manual change and void (TIME-3): 1 to 500 characters.
pub fn validate_reason(reason: &str) -> Result<()> {
    let mut v = Validator::new();
    v.required("reason", reason, MAX_REASON);
    v.finish()
}

/// Validates a manual entry before any database check.
pub fn validate_new_time_entry(input: &NewTimeEntry) -> Result<()> {
    let mut v = Validator::new();
    v.optional("notes", input.notes.as_deref(), MAX_NOTES);
    v.finish()?;
    validate_reason(&input.reason)?;
    validate_entry_times(input.clock_in, Some(input.clock_out), &input.breaks)
}

/// Validates the fields of a change that do not depend on the stored entry. The caller re-checks the
/// merged times with [`validate_entry_times`].
pub fn validate_update_time_entry(input: &UpdateTimeEntry, reason: &str) -> Result<()> {
    let mut v = Validator::new();
    if let Some(Some(notes)) = &input.notes {
        v.optional("notes", Some(notes), MAX_NOTES);
    }
    v.finish()?;
    validate_reason(reason)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Error;
    use chrono::TimeZone;

    fn t(h: u32, m: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 3, 2, h, m, 0).unwrap()
    }

    fn entry(clock_in: DateTime<Utc>, clock_out: Option<DateTime<Utc>>) -> TimeEntry {
        TimeEntry {
            id: Uuid::from_u128(1),
            organization_id: Uuid::nil(),
            worker_id: Uuid::from_u128(9),
            role_id: Uuid::from_u128(5),
            location_id: None,
            shift_id: None,
            clock_in,
            clock_out,
            breaks: vec![],
            source: EntrySource::Clock,
            notes: None,
            work_date: NaiveDate::from_ymd_opt(2026, 3, 2).unwrap(),
            locked: false,
            voided: false,
            created_by: Uuid::nil(),
            created_at: clock_in,
            updated_at: clock_in,
        }
    }

    fn brk(start: DateTime<Utc>, end: Option<DateTime<Utc>>, paid: bool) -> Break {
        Break { start, end, paid }
    }

    #[test]
    fn worked_minutes_table() {
        type Case = (&'static str, Vec<Break>, Option<DateTime<Utc>>, Option<i64>);
        let cases: Vec<Case> = vec![
            ("open entry has no hours", vec![], None, None),
            ("no breaks", vec![], Some(t(17, 0)), Some(480)),
            (
                "paid break is not subtracted",
                vec![brk(t(12, 0), Some(t(12, 30)), true)],
                Some(t(17, 0)),
                Some(480),
            ),
            (
                "unpaid break is subtracted",
                vec![brk(t(12, 0), Some(t(12, 30)), false)],
                Some(t(17, 0)),
                Some(450),
            ),
            (
                "mixed breaks",
                vec![
                    brk(t(10, 0), Some(t(10, 15)), true),
                    brk(t(12, 0), Some(t(12, 45)), false),
                ],
                Some(t(17, 0)),
                Some(435),
            ),
            (
                "unfinished unpaid break runs to clock out",
                vec![brk(t(16, 0), None, false)],
                Some(t(17, 0)),
                Some(420),
            ),
        ];
        for (name, breaks, out, want) in cases {
            let mut e = entry(t(9, 0), out);
            e.breaks = breaks;
            assert_eq!(worked_minutes(&e).map(|m| m.0), want, "case: {name}");
        }
    }

    #[test]
    fn exceptions_table() {
        let now = t(12, 0);
        let shift = Some((t(9, 0), t(17, 0)));
        let other = |start, end| {
            let mut o = entry(start, end);
            o.id = Uuid::from_u128(2);
            o
        };
        type Shift = (DateTime<Utc>, DateTime<Utc>);
        type Case = (
            &'static str,
            TimeEntry,
            Vec<TimeEntry>,
            Option<Shift>,
            DateTime<Utc>,
            Vec<Exception>,
        );
        let cases: Vec<Case> = vec![
            (
                "on time, closed, scheduled",
                entry(t(9, 0), Some(t(17, 0))),
                vec![],
                shift,
                now,
                vec![],
            ),
            (
                "open 17h is a missed punch",
                entry(t(0, 0), None),
                vec![],
                shift,
                t(17, 0),
                vec![Exception::MissedPunch, Exception::FarFromSchedule],
            ),
            (
                "open 2h is not missed",
                entry(t(10, 0), None),
                vec![],
                shift,
                t(12, 0),
                vec![Exception::FarFromSchedule],
            ),
            (
                "closed over 16h is a long shift",
                entry(t(0, 0), Some(t(17, 0))),
                vec![],
                shift,
                now,
                vec![Exception::LongShift, Exception::FarFromSchedule],
            ),
            (
                "exactly 16h is not long",
                entry(t(1, 0), Some(t(17, 0))),
                vec![],
                shift,
                now,
                vec![Exception::FarFromSchedule],
            ),
            (
                "overlapping another entry",
                entry(t(9, 0), Some(t(12, 0))),
                vec![other(t(11, 0), Some(t(13, 0)))],
                shift,
                now,
                vec![Exception::Overlap, Exception::FarFromSchedule],
            ),
            (
                "back-to-back is not an overlap",
                entry(t(9, 0), Some(t(12, 0))),
                vec![other(t(12, 0), Some(t(13, 0)))],
                shift,
                now,
                vec![Exception::FarFromSchedule],
            ),
            (
                "no shift is unscheduled",
                entry(t(9, 0), Some(t(17, 0))),
                vec![],
                None,
                now,
                vec![Exception::Unscheduled],
            ),
            (
                "31 minutes late is far from schedule",
                entry(t(9, 31), Some(t(17, 0))),
                vec![],
                shift,
                now,
                vec![Exception::FarFromSchedule],
            ),
            (
                "30 minutes late is within tolerance",
                entry(t(9, 30), Some(t(17, 0))),
                vec![],
                shift,
                now,
                vec![],
            ),
            (
                "leaving late is far from schedule",
                entry(t(9, 0), Some(t(18, 0))),
                vec![],
                shift,
                now,
                vec![Exception::FarFromSchedule],
            ),
        ];
        for (name, e, others, sh, at, want) in cases {
            assert_eq!(exceptions(&e, &others, sh, at), want, "case: {name}");
        }
    }

    #[test]
    fn voided_entries_have_no_exceptions() {
        let mut e = entry(t(0, 0), None);
        e.voided = true;
        assert!(exceptions(&e, &[], None, t(23, 0)).is_empty());
    }

    #[test]
    fn breaks_must_fit_the_entry() {
        assert!(
            validate_entry_times(
                t(9, 0),
                Some(t(17, 0)),
                &[brk(t(12, 0), Some(t(12, 30)), false)]
            )
            .is_ok()
        );
        assert!(validate_entry_times(t(9, 0), Some(t(8, 0)), &[]).is_err());
        assert!(
            validate_entry_times(
                t(9, 0),
                Some(t(17, 0)),
                &[brk(t(8, 0), Some(t(8, 30)), false)]
            )
            .is_err()
        );
        assert!(
            validate_entry_times(
                t(9, 0),
                Some(t(17, 0)),
                &[brk(t(12, 0), Some(t(18, 0)), false)]
            )
            .is_err()
        );
        assert!(
            validate_entry_times(t(9, 0), Some(t(17, 0)), &[brk(t(12, 0), None, false)]).is_err()
        );
        assert!(validate_entry_times(t(9, 0), None, &[brk(t(12, 0), None, false)]).is_ok());
        assert!(
            validate_entry_times(
                t(9, 0),
                Some(t(17, 0)),
                &[
                    brk(t(12, 0), Some(t(12, 30)), false),
                    brk(t(12, 15), Some(t(12, 45)), false)
                ]
            )
            .is_err()
        );
    }

    #[test]
    fn reason_is_required() {
        assert!(validate_reason("Forgot to clock out").is_ok());
        assert!(validate_reason("   ").is_err());
        assert!(validate_reason(&"x".repeat(501)).is_err());
    }

    #[test]
    fn manual_entry_needs_reason_and_end() {
        let input = NewTimeEntry {
            worker_id: Uuid::nil(),
            role_id: Uuid::nil(),
            location_id: None,
            shift_id: None,
            clock_in: t(9, 0),
            clock_out: t(17, 0),
            breaks: vec![],
            notes: None,
            reason: "".into(),
        };
        let Err(Error::Validation(errs)) = validate_new_time_entry(&input) else {
            panic!("missing reason must fail")
        };
        assert_eq!(errs[0].field, "reason");
        let ok = NewTimeEntry {
            reason: "Phone clock was dead".into(),
            ..input
        };
        assert!(validate_new_time_entry(&ok).is_ok());
    }

    #[test]
    fn update_null_clears_and_absent_keeps() {
        let clear: UpdateTimeEntry = serde_json::from_str(r#"{"clock_out": null}"#).unwrap();
        assert_eq!(clear.clock_out, Some(None));
        let keep: UpdateTimeEntry = serde_json::from_str("{}").unwrap();
        assert_eq!(keep.clock_out, None);
    }

    #[test]
    fn source_round_trips() {
        for s in [EntrySource::Clock, EntrySource::Manual, EntrySource::Import] {
            assert_eq!(EntrySource::parse(s.as_str()), Some(s));
        }
        assert_eq!(EntrySource::parse("nope"), None);
    }
}
