//! Timesheets per pay period (WP-306, TIME-4, TIME-5). Pure rules only: status transitions, comment
//! validation and the day, week and total summary. Storage lives in `hrms_store::timesheets`.
//! See docs/engineering/v0.3-v0.5-design.md (module `timesheets`).
//!
//! Weeks are Sunday-to-Saturday workweeks (`time::workweek`). Totals count only the entries passed in,
//! so a week that crosses a period boundary shows the hours that fall inside this period.
use std::collections::BTreeMap;

use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::pay_periods::PayPeriod;
use crate::time::{Minutes, workweek};
use crate::time_entries::EntryView;
use crate::validate::Validator;
use crate::{Error, Result};

/// Longest allowed comment or rejection text.
pub const MAX_COMMENT: usize = 1000;
/// Most ids accepted by one bulk approval.
pub const MAX_BULK_APPROVE: usize = 500;

/// Where a timesheet is in its review.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimesheetStatus {
    Draft,
    Submitted,
    Approved,
    /// Approved and locked by a pay run (WP-404). Entries are locked too. No unlock in v0.3.
    Locked,
}

impl TimesheetStatus {
    /// The stored and API spelling, e.g. "submitted".
    pub fn as_str(self) -> &'static str {
        match self {
            TimesheetStatus::Draft => "draft",
            TimesheetStatus::Submitted => "submitted",
            TimesheetStatus::Approved => "approved",
            TimesheetStatus::Locked => "locked",
        }
    }

    /// Inverse of `as_str`.
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "draft" => TimesheetStatus::Draft,
            "submitted" => TimesheetStatus::Submitted,
            "approved" => TimesheetStatus::Approved,
            "locked" => TimesheetStatus::Locked,
            _ => return None,
        })
    }
}

/// A review action on a timesheet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Submit,
    Approve,
    /// Sends the timesheet back to the worker. Allowed from submitted or approved.
    Reject,
    Lock,
}

/// The status after `action`, or a `Conflict` when the action is not allowed from `current`.
///
/// - submit: draft → submitted
/// - approve: submitted → approved
/// - reject: submitted or approved → draft
/// - lock: approved → locked
pub fn next_status(current: TimesheetStatus, action: Action) -> Result<TimesheetStatus> {
    use TimesheetStatus::*;
    Ok(match (current, action) {
        (Draft, Action::Submit) => Submitted,
        (Submitted, Action::Approve) => Approved,
        (Submitted | Approved, Action::Reject) => Draft,
        (Approved, Action::Lock) => Locked,
        _ => {
            let verb = match action {
                Action::Submit => "submitted",
                Action::Approve => "approved",
                Action::Reject => "rejected",
                Action::Lock => "locked",
            };
            return Err(Error::Conflict(format!(
                "a {} timesheet cannot be {verb}",
                current.as_str()
            )));
        }
    })
}

/// A note on a timesheet. Stored in the timesheet's JSON `comments` list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Comment {
    /// The user who wrote the note.
    pub author: Uuid,
    pub text: String,
    pub at: DateTime<Utc>,
}

/// One worker's timesheet for one pay period. Unique per (worker, pay period).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Timesheet {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub worker_id: Uuid,
    pub pay_period_id: Uuid,
    pub status: TimesheetStatus,
    pub submitted_at: Option<DateTime<Utc>>,
    pub approved_by: Option<Uuid>,
    pub approved_at: Option<DateTime<Utc>>,
    pub locked_at: Option<DateTime<Utc>>,
    pub comments: Vec<Comment>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Hours summed from a set of entries. Voided and open entries add no hours.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Totals {
    /// Hours per work date, in date order. Only dates with hours appear.
    pub days: Vec<(NaiveDate, Minutes)>,
    pub total: Minutes,
    /// Hours per workweek, keyed by the Sunday that starts the week.
    pub weeks: Vec<(NaiveDate, Minutes)>,
    /// Exceptions raised across the entries (voided entries raise none).
    pub exceptions: usize,
}

/// A timesheet with its pay period, its entries (WP-305 list output) and the summary. Response only.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TimesheetView {
    pub timesheet: Timesheet,
    pub period: PayPeriod,
    pub entries: Vec<EntryView>,
    pub days: Vec<(NaiveDate, Minutes)>,
    pub total: Minutes,
    pub weeks: Vec<(NaiveDate, Minutes)>,
    pub exceptions: usize,
}

/// Pure: sums the worked minutes of `entries` by work date and by workweek.
pub fn summarize(entries: &[EntryView]) -> Totals {
    let mut days: BTreeMap<NaiveDate, Minutes> = BTreeMap::new();
    let mut weeks: BTreeMap<NaiveDate, Minutes> = BTreeMap::new();
    let mut totals = Totals::default();
    for v in entries {
        totals.exceptions += v.exceptions.len();
        if v.entry.voided {
            continue;
        }
        let Some(minutes) = v.worked_minutes else {
            continue;
        };
        *days.entry(v.entry.work_date).or_default() += minutes;
        *weeks.entry(workweek(v.entry.work_date).0).or_default() += minutes;
        totals.total += minutes;
    }
    totals.days = days.into_iter().collect();
    totals.weeks = weeks.into_iter().collect();
    totals
}

/// Body of `POST /timesheets/{id}/comment` and `POST /timesheets/{id}/reject`. `text` is required.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommentInput {
    pub text: String,
}

/// Body of `POST /timesheets/bulk-approve`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BulkApproveInput {
    pub ids: Vec<Uuid>,
}

/// Query of `GET /timesheets`. All filters are optional.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TimesheetFilter {
    pub period_id: Option<Uuid>,
    pub status: Option<TimesheetStatus>,
    pub worker_id: Option<Uuid>,
}

/// One id's outcome in a bulk approval. `error` is set when that timesheet was not approved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BulkResult {
    pub id: Uuid,
    pub ok: bool,
    pub error: Option<String>,
}

/// Pure: a comment or rejection text is 1 to 1000 characters after trimming. Returns the trimmed text.
pub fn validate_comment(input: &CommentInput) -> Result<String> {
    let mut v = Validator::new();
    v.required("text", &input.text, MAX_COMMENT);
    v.finish()?;
    Ok(input.text.trim().to_string())
}

/// Pure: a bulk approval names 1 to 500 ids.
pub fn validate_bulk_approve(input: &BulkApproveInput) -> Result<()> {
    let mut v = Validator::new();
    v.check(!input.ids.is_empty(), "ids", "must not be empty");
    v.check(
        input.ids.len() <= MAX_BULK_APPROVE,
        "ids",
        "must have at most 500 ids",
    );
    v.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::time_entries::{EntrySource, Exception, TimeEntry};
    use chrono::TimeZone;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    fn entry(
        work_date: NaiveDate,
        minutes: Option<i64>,
        voided: bool,
        exceptions: usize,
    ) -> EntryView {
        let ts = Utc.with_ymd_and_hms(2026, 1, 1, 9, 0, 0).unwrap();
        EntryView {
            entry: TimeEntry {
                id: Uuid::nil(),
                organization_id: Uuid::nil(),
                worker_id: Uuid::nil(),
                role_id: Uuid::nil(),
                location_id: None,
                shift_id: None,
                clock_in: ts,
                clock_out: minutes.map(|_| ts),
                breaks: vec![],
                source: EntrySource::Clock,
                notes: None,
                work_date,
                locked: false,
                voided,
                created_by: Uuid::nil(),
                created_at: ts,
                updated_at: ts,
            },
            worked_minutes: minutes.map(Minutes),
            exceptions: (0..exceptions).map(|_| Exception::Overlap).collect(),
        }
    }

    #[test]
    fn status_round_trips() {
        for s in [
            TimesheetStatus::Draft,
            TimesheetStatus::Submitted,
            TimesheetStatus::Approved,
            TimesheetStatus::Locked,
        ] {
            assert_eq!(TimesheetStatus::parse(s.as_str()), Some(s));
        }
        assert_eq!(TimesheetStatus::parse("paid"), None);
    }

    #[test]
    fn transitions_table() {
        use Action::*;
        use TimesheetStatus::*;
        let cases = [
            (Draft, Submit, Some(Submitted)),
            (Submitted, Approve, Some(Approved)),
            (Submitted, Reject, Some(Draft)),
            (Approved, Reject, Some(Draft)),
            (Approved, Lock, Some(Locked)),
            (Draft, Approve, None),
            (Draft, Reject, None),
            (Approved, Submit, None),
            (Submitted, Submit, None),
            (Submitted, Lock, None),
            (Locked, Reject, None),
            (Locked, Approve, None),
        ];
        for (from, action, want) in cases {
            match (next_status(from, action), want) {
                (Ok(got), Some(to)) => assert_eq!(got, to, "{from:?} {action:?}"),
                (Err(Error::Conflict(_)), None) => {}
                (got, want) => panic!("{from:?} {action:?}: got {got:?}, want {want:?}"),
            }
        }
    }

    #[test]
    fn summary_sums_days_and_weeks_across_a_boundary() {
        // Sat 2026-01-03 is in the workweek that starts Sun 2025-12-28. Sun 2026-01-04 starts the next.
        let entries = vec![
            entry(d(2026, 1, 3), Some(480), false, 0),
            entry(d(2026, 1, 4), Some(300), false, 1),
            entry(d(2026, 1, 4), Some(60), false, 0),
            entry(d(2026, 1, 5), None, false, 1), // open entry: no hours, one exception
            entry(d(2026, 1, 5), Some(120), true, 0), // voided: no hours
        ];
        let t = summarize(&entries);
        assert_eq!(
            t.days,
            vec![(d(2026, 1, 3), Minutes(480)), (d(2026, 1, 4), Minutes(360))]
        );
        assert_eq!(
            t.weeks,
            vec![
                (d(2025, 12, 28), Minutes(480)),
                (d(2026, 1, 4), Minutes(360))
            ]
        );
        assert_eq!(t.total, Minutes(840));
        assert_eq!(t.exceptions, 2);
    }

    #[test]
    fn empty_summary_is_zero() {
        assert_eq!(summarize(&[]), Totals::default());
    }

    #[test]
    fn comment_is_required_and_trimmed() {
        let ok = validate_comment(&CommentInput {
            text: "  Missed a break  ".into(),
        });
        assert_eq!(ok.unwrap(), "Missed a break");
        let long = "x".repeat(MAX_COMMENT + 1);
        for bad in ["", "   ", long.as_str()] {
            let Err(Error::Validation(errs)) = validate_comment(&CommentInput { text: bad.into() })
            else {
                panic!("{bad:?} must fail")
            };
            assert_eq!(errs[0].field, "text");
        }
    }

    #[test]
    fn bulk_approve_needs_ids_within_limit() {
        assert!(validate_bulk_approve(&BulkApproveInput { ids: vec![] }).is_err());
        let many = BulkApproveInput {
            ids: vec![Uuid::nil(); MAX_BULK_APPROVE + 1],
        };
        assert!(validate_bulk_approve(&many).is_err());
        assert!(
            validate_bulk_approve(&BulkApproveInput {
                ids: vec![Uuid::nil()]
            })
            .is_ok()
        );
    }

    #[test]
    fn inputs_reject_unknown_fields() {
        assert!(serde_json::from_str::<CommentInput>(r#"{"text":"a","x":1}"#).is_err());
        assert!(serde_json::from_str::<BulkApproveInput>(r#"{"ids":[],"x":1}"#).is_err());
        assert!(serde_json::from_str::<TimesheetFilter>(r#"{"nope":1}"#).is_err());
        let f: TimesheetFilter = serde_json::from_str(r#"{"status":"submitted"}"#).unwrap();
        assert_eq!(f.status, Some(TimesheetStatus::Submitted));
    }
}
