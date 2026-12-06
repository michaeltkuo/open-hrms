//! Time-off requests and approvals (PTO-3; WP-402).
//!
//! Pure rules and entity shapes only. Storage, permissions, balance checks and ledger postings
//! live in `hrms_store::time_off_requests`. Balances come from `hrms_core::time_off` (WP-401).
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::Result;
use crate::validate::Validator;

/// Most days one request may cover.
pub const MAX_DAYS: usize = 60;
/// Most minutes one day may carry (a full day).
pub const MAX_DAY_MINUTES: i64 = 1440;
/// Longest note or decision note.
pub const MAX_NOTE_LEN: usize = 500;

/// Where a request is in its life. Stored as TEXT with a CHECK constraint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequestStatus {
    /// Waiting for an approver. Its usage is not in the ledger yet.
    Pending,
    /// Approved. Its usage is in the ledger, one entry per day.
    Approved,
    /// Denied by an approver. Terminal.
    Denied,
    /// Withdrawn by the worker or cancelled by an approver. Terminal; approved usage is reversed.
    Cancelled,
}

impl RequestStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            RequestStatus::Pending => "pending",
            RequestStatus::Approved => "approved",
            RequestStatus::Denied => "denied",
            RequestStatus::Cancelled => "cancelled",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "pending" => RequestStatus::Pending,
            "approved" => RequestStatus::Approved,
            "denied" => RequestStatus::Denied,
            "cancelled" => RequestStatus::Cancelled,
            _ => return None,
        })
    }
}

/// Time taken on one day of a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DayPart {
    pub date: NaiveDate,
    /// 1 to 1440.
    pub minutes: i64,
}

/// A request for time off. `days` is stored as JSON; `start_date` and `end_date` are the first and
/// last day in it, stored as columns so other packages can query by date.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimeOffRequest {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub worker_id: Uuid,
    pub type_id: Uuid,
    pub days: Vec<DayPart>,
    pub start_date: NaiveDate,
    pub end_date: NaiveDate,
    pub total_minutes: i64,
    pub note: Option<String>,
    pub status: RequestStatus,
    pub decided_by: Option<Uuid>,
    pub decided_at: Option<DateTime<Utc>>,
    pub decision_note: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Response of a create: the request plus the holiday dates that were dropped from it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CreatedTimeOffRequest {
    #[serde(flatten)]
    pub request: TimeOffRequest,
    /// Requested dates that are holidays of the worker's legal employer. They are not charged.
    pub skipped_holidays: Vec<NaiveDate>,
}

/// Input for a new request. `worker_id` is the worker taking the time off.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewTimeOffRequest {
    pub worker_id: Uuid,
    pub type_id: Uuid,
    pub days: Vec<DayPart>,
    #[serde(default)]
    pub note: Option<String>,
}

/// Input for approving a request.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApproveTimeOffRequest {
    /// Owners only: approve even when the balance is short, leaving a negative balance.
    #[serde(default)]
    pub allow_negative: bool,
    #[serde(default)]
    pub note: Option<String>,
}

/// Input for denying a request. The note is required so the worker learns why.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DenyTimeOffRequest {
    pub note: String,
}

/// Checks a new request's shape: 1 to 60 days, each 1 to 1440 minutes, dates strictly ascending
/// (so unique and sorted), and a short note.
pub fn validate_new_time_off_request(input: &NewTimeOffRequest) -> Result<()> {
    let mut v = Validator::new();
    v.check(
        (1..=MAX_DAYS).contains(&input.days.len()),
        "days",
        "must have between 1 and 60 days",
    );
    for d in &input.days {
        v.check(
            (1..=MAX_DAY_MINUTES).contains(&d.minutes),
            "days",
            "each day must have between 1 and 1440 minutes",
        );
    }
    v.check(
        input.days.windows(2).all(|w| w[0].date < w[1].date),
        "days",
        "dates must be unique and in ascending order",
    );
    v.optional("note", input.note.as_deref(), MAX_NOTE_LEN);
    v.finish()
}

/// Checks an approval note, if one is given.
pub fn validate_approve_time_off_request(input: &ApproveTimeOffRequest) -> Result<()> {
    let mut v = Validator::new();
    v.optional("note", input.note.as_deref(), MAX_NOTE_LEN);
    v.finish()
}

/// Checks a denial: the note is required.
pub fn validate_deny_time_off_request(input: &DenyTimeOffRequest) -> Result<()> {
    let mut v = Validator::new();
    v.required("note", &input.note, MAX_NOTE_LEN);
    v.finish()
}

/// Splits requested days into the days that are charged and the holiday dates that are dropped.
/// Keeps the input order.
pub fn split_holidays(days: &[DayPart], holidays: &[NaiveDate]) -> (Vec<DayPart>, Vec<NaiveDate>) {
    let mut kept = Vec::new();
    let mut skipped = Vec::new();
    for d in days {
        if holidays.contains(&d.date) {
            skipped.push(d.date);
        } else {
            kept.push(*d);
        }
    }
    (kept, skipped)
}

/// First and last date of a non-empty list of days (days are sorted ascending).
pub fn span(days: &[DayPart]) -> Option<(NaiveDate, NaiveDate)> {
    Some((days.first()?.date, days.last()?.date))
}

/// Sum of minutes over the days.
pub fn total_minutes(days: &[DayPart]) -> i64 {
    days.iter().map(|d| d.minutes).sum()
}

/// Minutes of `days` dated on or before `through`.
pub fn minutes_through(days: &[DayPart], through: NaiveDate) -> i64 {
    days.iter()
        .filter(|d| d.date <= through)
        .map(|d| d.minutes)
        .sum()
}

/// Whether a balance covers a request once other pending requests are set aside.
pub fn balance_covers(balance: i64, other_pending: i64, needed: i64) -> bool {
    balance - other_pending >= needed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Error;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    fn part(date: NaiveDate, minutes: i64) -> DayPart {
        DayPart { date, minutes }
    }

    fn req(days: Vec<DayPart>) -> NewTimeOffRequest {
        NewTimeOffRequest {
            worker_id: Uuid::nil(),
            type_id: Uuid::nil(),
            days,
            note: None,
        }
    }

    #[test]
    fn status_round_trips() {
        for s in [
            RequestStatus::Pending,
            RequestStatus::Approved,
            RequestStatus::Denied,
            RequestStatus::Cancelled,
        ] {
            assert_eq!(RequestStatus::parse(s.as_str()), Some(s));
        }
        assert_eq!(RequestStatus::parse("archived"), None);
    }

    #[test]
    fn request_shape_rules() {
        let ok = vec![part(d(2026, 7, 1), 480), part(d(2026, 7, 2), 240)];
        let cases: Vec<(&str, NewTimeOffRequest, bool)> = vec![
            ("one full day", req(vec![part(d(2026, 7, 1), 1440)]), true),
            ("two days", req(ok.clone()), true),
            ("no days", req(vec![]), false),
            (
                "61 days",
                req((0..61)
                    .map(|i| part(d(2026, 1, 1) + chrono::Days::new(i), 60))
                    .collect()),
                false,
            ),
            ("zero minutes", req(vec![part(d(2026, 7, 1), 0)]), false),
            ("over a day", req(vec![part(d(2026, 7, 1), 1441)]), false),
            (
                "duplicate date",
                req(vec![part(d(2026, 7, 1), 60), part(d(2026, 7, 1), 60)]),
                false,
            ),
            (
                "descending",
                req(vec![part(d(2026, 7, 2), 60), part(d(2026, 7, 1), 60)]),
                false,
            ),
            (
                "note too long",
                NewTimeOffRequest {
                    note: Some("x".repeat(MAX_NOTE_LEN + 1)),
                    ..req(ok)
                },
                false,
            ),
        ];
        for (name, input, want_ok) in cases {
            let got = validate_new_time_off_request(&input);
            assert_eq!(got.is_ok(), want_ok, "case: {name}");
            if !want_ok {
                assert!(matches!(got, Err(Error::Validation(_))), "case: {name}");
            }
        }
    }

    #[test]
    fn deny_needs_a_note() {
        assert!(validate_deny_time_off_request(&DenyTimeOffRequest { note: "  ".into() }).is_err());
        assert!(
            validate_deny_time_off_request(&DenyTimeOffRequest {
                note: "Overlaps the launch".into()
            })
            .is_ok()
        );
    }

    #[test]
    fn approve_note_is_optional_but_bounded() {
        assert!(
            validate_approve_time_off_request(&ApproveTimeOffRequest {
                allow_negative: false,
                note: None
            })
            .is_ok()
        );
        assert!(
            validate_approve_time_off_request(&ApproveTimeOffRequest {
                allow_negative: true,
                note: Some("x".repeat(MAX_NOTE_LEN + 1))
            })
            .is_err()
        );
    }

    #[test]
    fn holidays_are_split_out_in_order() {
        let days = vec![
            part(d(2026, 7, 2), 480),
            part(d(2026, 7, 3), 480),
            part(d(2026, 7, 6), 480),
        ];
        let (kept, skipped) = split_holidays(&days, &[d(2026, 7, 3)]);
        assert_eq!(
            kept,
            vec![part(d(2026, 7, 2), 480), part(d(2026, 7, 6), 480)]
        );
        assert_eq!(skipped, vec![d(2026, 7, 3)]);

        let (kept, skipped) = split_holidays(&days, &[]);
        assert_eq!(kept.len(), 3);
        assert!(skipped.is_empty());
    }

    #[test]
    fn span_total_and_minutes_through() {
        let days = vec![
            part(d(2026, 7, 1), 480),
            part(d(2026, 7, 2), 240),
            part(d(2026, 7, 3), 60),
        ];
        assert_eq!(span(&days), Some((d(2026, 7, 1), d(2026, 7, 3))));
        assert_eq!(span(&[]), None);
        assert_eq!(total_minutes(&days), 780);
        assert_eq!(minutes_through(&days, d(2026, 6, 30)), 0);
        assert_eq!(minutes_through(&days, d(2026, 7, 2)), 720);
        assert_eq!(minutes_through(&days, d(2026, 7, 9)), 780);
    }

    #[test]
    fn balance_covers_table() {
        let cases: &[(i64, i64, i64, bool)] = &[
            (480, 0, 480, true),
            (480, 0, 481, false),
            // A pending request already claims 240 of the 480.
            (480, 240, 240, true),
            (480, 240, 241, false),
            // Negative balances never cover anything.
            (-60, 0, 1, false),
        ];
        for &(balance, pending, needed, want) in cases {
            assert_eq!(
                balance_covers(balance, pending, needed),
                want,
                "{balance} - {pending} >= {needed}"
            );
        }
    }
}
