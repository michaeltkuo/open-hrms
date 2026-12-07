//! Events, shifts and assignments (SCH-1, SCH-2, SCH-3, SCH-9, SCH-10). See docs/engineering/v0.3-v0.5-design.md (WP-302).
//!
//! Pure types and rules only. Cross-entity checks (location, role, event, worker) live in the store.
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use uuid::Uuid;

use crate::Result;
use crate::agreements::{AgreementCheckInput, PayLineInput, check_pay_lines};
use crate::serde_util::double_option;
use crate::time::minutes_between;
use crate::validate::Validator;
use crate::workers::{WorkerStatus, WorkerType};

/// Longest allowed event name, in characters.
pub const EVENT_NAME_MAX: usize = 200;
/// Longest allowed notes text on an event or shift, in characters.
pub const NOTES_MAX: usize = 2000;
/// Largest allowed gap between an event's `starts_on` and `ends_on`, in days.
pub const MAX_EVENT_SPAN_DAYS: i64 = 31;
/// Longest allowed shift, in minutes (24 hours).
pub const MAX_SHIFT_MINUTES: i64 = 24 * 60;
/// Largest allowed unpaid break, in minutes.
pub const MAX_BREAK_MINUTES: i64 = 240;
/// Headcount bounds for one shift.
pub const MIN_HEADCOUNT: i32 = 1;
pub const MAX_HEADCOUNT: i32 = 100;
/// Most shift ids one publish call may name.
pub const MAX_PUBLISH_IDS: usize = 200;

/// Lifecycle of an event. Cancelling is a separate action; `cancelled` cannot be set by an update.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventStatus {
    Draft,
    Confirmed,
    Cancelled,
}

impl EventStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            EventStatus::Draft => "draft",
            EventStatus::Confirmed => "confirmed",
            EventStatus::Cancelled => "cancelled",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "draft" => EventStatus::Draft,
            "confirmed" => EventStatus::Confirmed,
            "cancelled" => EventStatus::Cancelled,
            _ => return None,
        })
    }
}

/// How a shift's open slots are filled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum FillMethod {
    /// A manager assigns workers. The default.
    #[default]
    Assign,
    /// Workers claim open slots themselves (WP-303).
    Claim,
    /// Workers request a slot and a manager approves (WP-303).
    Request,
}

impl FillMethod {
    pub fn as_str(self) -> &'static str {
        match self {
            FillMethod::Assign => "assign",
            FillMethod::Claim => "claim",
            FillMethod::Request => "request",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "assign" => FillMethod::Assign,
            "claim" => FillMethod::Claim,
            "request" => FillMethod::Request,
            _ => return None,
        })
    }
}

/// Lifecycle of a shift. Drafts are invisible to workers; published shifts can be assigned and notify.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShiftStatus {
    Draft,
    Published,
    Cancelled,
}

impl ShiftStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            ShiftStatus::Draft => "draft",
            ShiftStatus::Published => "published",
            ShiftStatus::Cancelled => "cancelled",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "draft" => ShiftStatus::Draft,
            "published" => ShiftStatus::Published,
            "cancelled" => ShiftStatus::Cancelled,
            _ => return None,
        })
    }
}

/// State of one worker on one shift.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssignmentStatus {
    Assigned,
    /// A contractor gig offer awaiting an answer (WP-303).
    Offered,
    Declined,
    Dropped,
    Removed,
}

impl AssignmentStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            AssignmentStatus::Assigned => "assigned",
            AssignmentStatus::Offered => "offered",
            AssignmentStatus::Declined => "declined",
            AssignmentStatus::Dropped => "dropped",
            AssignmentStatus::Removed => "removed",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "assigned" => AssignmentStatus::Assigned,
            "offered" => AssignmentStatus::Offered,
            "declined" => AssignmentStatus::Declined,
            "dropped" => AssignmentStatus::Dropped,
            "removed" => AssignmentStatus::Removed,
            _ => return None,
        })
    }
}

/// A dated block of work, such as a festival or a wedding weekend.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub name: String,
    pub location_id: Option<Uuid>,
    pub starts_on: NaiveDate,
    pub ends_on: NaiveDate,
    pub notes: Option<String>,
    pub custom_fields: Map<String, Value>,
    pub status: EventStatus,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Input for `create_event`. New events start as `draft`.
#[derive(Debug, Clone, Deserialize)]
pub struct NewEvent {
    pub name: String,
    #[serde(default)]
    pub location_id: Option<Uuid>,
    pub starts_on: NaiveDate,
    pub ends_on: NaiveDate,
    #[serde(default)]
    pub notes: Option<String>,
    #[serde(default)]
    pub custom_fields: Map<String, Value>,
}

/// Input for `update_event`. Absent fields are unchanged; `null` clears nullable fields.
/// `custom_fields` is a patch merged into the stored values.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct UpdateEvent {
    pub name: Option<String>,
    #[serde(default, deserialize_with = "double_option")]
    pub location_id: Option<Option<Uuid>>,
    pub starts_on: Option<NaiveDate>,
    pub ends_on: Option<NaiveDate>,
    #[serde(default, deserialize_with = "double_option")]
    pub notes: Option<Option<String>>,
    pub custom_fields: Option<Map<String, Value>>,
    /// `draft` or `confirmed`. Use the cancel action to cancel.
    pub status: Option<EventStatus>,
}

/// A slot of work at one location for one role, within an optional event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Shift {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub event_id: Option<Uuid>,
    pub location_id: Uuid,
    pub role_id: Uuid,
    pub starts_at: DateTime<Utc>,
    pub ends_at: DateTime<Utc>,
    pub unpaid_break_minutes: i64,
    pub headcount: i32,
    pub fill_method: FillMethod,
    /// Pay that replaces the role's default for this shift only.
    pub pay_override: Option<PayLineInput>,
    pub notes: Option<String>,
    pub status: ShiftStatus,
    pub published_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Input for `create_shift`. Absent `unpaid_break_minutes` is 0, absent `headcount` is 1,
/// absent `fill_method` is `assign`. New shifts start as `draft`.
#[derive(Debug, Clone, Deserialize)]
pub struct NewShift {
    #[serde(default)]
    pub event_id: Option<Uuid>,
    pub location_id: Uuid,
    pub role_id: Uuid,
    pub starts_at: DateTime<Utc>,
    pub ends_at: DateTime<Utc>,
    #[serde(default)]
    pub unpaid_break_minutes: Option<i64>,
    #[serde(default)]
    pub headcount: Option<i32>,
    #[serde(default)]
    pub fill_method: Option<FillMethod>,
    #[serde(default)]
    pub pay_override: Option<PayLineInput>,
    #[serde(default)]
    pub notes: Option<String>,
}

/// Input for `update_shift`. Absent fields are unchanged; `null` clears nullable fields.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct UpdateShift {
    #[serde(default, deserialize_with = "double_option")]
    pub event_id: Option<Option<Uuid>>,
    pub location_id: Option<Uuid>,
    pub role_id: Option<Uuid>,
    pub starts_at: Option<DateTime<Utc>>,
    pub ends_at: Option<DateTime<Utc>>,
    pub unpaid_break_minutes: Option<i64>,
    pub headcount: Option<i32>,
    pub fill_method: Option<FillMethod>,
    #[serde(default, deserialize_with = "double_option")]
    pub pay_override: Option<Option<PayLineInput>>,
    #[serde(default, deserialize_with = "double_option")]
    pub notes: Option<Option<String>>,
}

/// One worker's place on one shift.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Assignment {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub shift_id: Uuid,
    pub worker_id: Uuid,
    pub status: AssignmentStatus,
    pub assigned_by: Uuid,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// A shift with its currently assigned workers and remaining open slots.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShiftView {
    #[serde(flatten)]
    pub shift: Shift,
    /// Assignments with status `assigned` only.
    pub assigned: Vec<Assignment>,
    pub open_slots: i32,
}

/// Query filter for `list_shifts`. `from` and `to` are work dates in each shift's location time zone,
/// inclusive. Every other field is an exact match when set.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ShiftFilter {
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
    pub location_id: Option<Uuid>,
    pub event_id: Option<Uuid>,
    pub role_id: Option<Uuid>,
    pub worker_id: Option<Uuid>,
    pub status: Option<ShiftStatus>,
}

/// A shift as a worker sees it: the shift plus the names a worker cannot look up (`/job-roles`,
/// `/work-locations` and `/events` are manager-only). Returned by `GET /me/shifts`, and embedded in board
/// and offer items. `event_name` is null when the shift has no event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MyShift {
    #[serde(flatten)]
    pub shift: Shift,
    pub role_name: String,
    pub location_name: String,
    /// IANA time zone of the shift's location.
    pub location_time_zone: String,
    pub event_name: Option<String>,
}

/// A job role, as listed by `GET /me/roles`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobRoleRef {
    pub id: Uuid,
    pub name: String,
}

/// Validates an event's name, notes and date range (`ends_on` on or after `starts_on`, at most
/// `MAX_EVENT_SPAN_DAYS` apart). Used for creates and for updates after merging the patch.
pub fn validate_event_fields(
    name: &str,
    starts_on: NaiveDate,
    ends_on: NaiveDate,
    notes: Option<&str>,
) -> Result<()> {
    let mut v = Validator::new();
    v.required("name", name, EVENT_NAME_MAX);
    v.optional("notes", notes, NOTES_MAX);
    v.check(
        ends_on >= starts_on,
        "ends_on",
        "must be on or after starts_on",
    );
    if ends_on >= starts_on {
        v.check(
            (ends_on - starts_on).num_days() <= MAX_EVENT_SPAN_DAYS,
            "ends_on",
            "must be at most 31 days after starts_on",
        );
    }
    v.finish()
}

pub fn validate_new_event(input: &NewEvent) -> Result<()> {
    validate_event_fields(
        &input.name,
        input.starts_on,
        input.ends_on,
        input.notes.as_deref(),
    )
}

/// Field-level checks for an update. Date and name rules run on the merged result in the store.
pub fn validate_update_event(input: &UpdateEvent) -> Result<()> {
    let mut v = Validator::new();
    if input.status == Some(EventStatus::Cancelled) {
        v.error("status", "use the cancel action to cancel an event");
    }
    v.finish()
}

/// Validates the times, break, headcount, notes and optional pay override of a shift.
/// Used for creates and for updates after merging the patch.
pub fn validate_shift_values(
    starts_at: DateTime<Utc>,
    ends_at: DateTime<Utc>,
    unpaid_break_minutes: i64,
    headcount: i32,
    pay_override: Option<&PayLineInput>,
    notes: Option<&str>,
) -> Result<()> {
    let mut v = Validator::new();
    v.check(ends_at > starts_at, "ends_at", "must be after starts_at");
    if ends_at > starts_at {
        let length = minutes_between(starts_at, ends_at).0;
        v.check(
            length <= MAX_SHIFT_MINUTES,
            "ends_at",
            "shift must be at most 24 hours long",
        );
        v.check(
            (0..=MAX_BREAK_MINUTES).contains(&unpaid_break_minutes)
                && unpaid_break_minutes < length,
            "unpaid_break_minutes",
            "must be between 0 and 240 and shorter than the shift",
        );
    } else {
        v.check(
            (0..=MAX_BREAK_MINUTES).contains(&unpaid_break_minutes),
            "unpaid_break_minutes",
            "must be between 0 and 240",
        );
    }
    v.check(
        (MIN_HEADCOUNT..=MAX_HEADCOUNT).contains(&headcount),
        "headcount",
        "must be between 1 and 100",
    );
    v.optional("notes", notes, NOTES_MAX);
    if let Some(pl) = pay_override {
        // Reuse the agreement pay-line rules. Field names are rewritten from `lines[0].x` to `pay_override.x`.
        let check = check_pay_lines(&AgreementCheckInput {
            worker_type: WorkerType::Employee,
            flsa_status: None,
            state: "FL".into(),
            date: starts_at.date_naive(),
            lines: vec![pl.clone()],
        });
        for e in check.errors {
            v.error(&e.field.replace("lines[0]", "pay_override"), &e.message);
        }
    }
    v.finish()
}

/// Validates a new shift. Absent defaults are applied the same way the store applies them.
pub fn validate_new_shift(input: &NewShift) -> Result<()> {
    validate_shift_values(
        input.starts_at,
        input.ends_at,
        input.unpaid_break_minutes.unwrap_or(0),
        input.headcount.unwrap_or(1),
        input.pay_override.as_ref(),
        input.notes.as_deref(),
    )
}

/// Checks the ids of a publish call: at least one, at most `MAX_PUBLISH_IDS`.
pub fn validate_publish_ids(ids: &[Uuid]) -> Result<()> {
    let mut v = Validator::new();
    v.check(!ids.is_empty(), "ids", "must name at least one shift");
    v.check(
        ids.len() <= MAX_PUBLISH_IDS,
        "ids",
        "must name at most 200 shifts",
    );
    v.finish()
}

/// Open slots on a shift: headcount minus workers assigned, never below zero.
pub fn open_slots(headcount: i32, assigned: usize) -> i32 {
    let assigned = i32::try_from(assigned).unwrap_or(i32::MAX);
    (headcount - assigned).max(0)
}

/// Only active and onboarding workers can be scheduled. Candidates, inactive and terminated workers cannot.
pub fn can_be_scheduled(status: WorkerStatus) -> bool {
    matches!(status, WorkerStatus::Active | WorkerStatus::Onboarding)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Error;
    use crate::agreements::PayBasis;
    use crate::money::Cents;
    use chrono::{NaiveDate, TimeZone};

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    fn t(h: u32, m: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 12, h, m, 0).unwrap()
    }

    fn fields(err: Result<()>) -> Vec<String> {
        match err {
            Err(Error::Validation(errs)) => errs.into_iter().map(|e| e.field).collect(),
            Err(e) => panic!("unexpected error {e:?}"),
            Ok(()) => Vec::new(),
        }
    }

    #[test]
    fn enums_round_trip() {
        for s in ["draft", "confirmed", "cancelled"] {
            assert_eq!(EventStatus::parse(s).unwrap().as_str(), s);
        }
        for s in ["assign", "claim", "request"] {
            assert_eq!(FillMethod::parse(s).unwrap().as_str(), s);
        }
        for s in ["draft", "published", "cancelled"] {
            assert_eq!(ShiftStatus::parse(s).unwrap().as_str(), s);
        }
        for s in ["assigned", "offered", "declined", "dropped", "removed"] {
            assert_eq!(AssignmentStatus::parse(s).unwrap().as_str(), s);
        }
        assert!(ShiftStatus::parse("open").is_none());
        assert_eq!(FillMethod::default(), FillMethod::Assign);
    }

    #[test]
    fn event_validation_table() {
        let ok = |name: &str, s: NaiveDate, e: NaiveDate| {
            fields(validate_event_fields(name, s, e, None))
        };
        assert!(ok("Gala", d(2026, 12, 12), d(2026, 12, 12)).is_empty());
        assert!(ok("Gala", d(2026, 12, 12), d(2027, 1, 12)).is_empty()); // exactly 31 days
        assert_eq!(ok(" ", d(2026, 12, 12), d(2026, 12, 12)), ["name"]);
        assert_eq!(
            ok(&"x".repeat(201), d(2026, 12, 12), d(2026, 12, 12)),
            ["name"]
        );
        assert_eq!(ok("Gala", d(2026, 12, 12), d(2026, 12, 11)), ["ends_on"]);
        assert_eq!(ok("Gala", d(2026, 12, 12), d(2027, 1, 13)), ["ends_on"]); // 32 days
        assert!(
            fields(validate_event_fields(
                "Gala",
                d(2026, 1, 1),
                d(2026, 1, 1),
                Some(&"n".repeat(2001))
            ))
            .contains(&"notes".to_string())
        );
    }

    #[test]
    fn update_event_rejects_cancelled_status() {
        let mut u = UpdateEvent::default();
        assert!(validate_update_event(&u).is_ok());
        u.status = Some(EventStatus::Confirmed);
        assert!(validate_update_event(&u).is_ok());
        u.status = Some(EventStatus::Cancelled);
        assert_eq!(fields(validate_update_event(&u)), ["status"]);
    }

    #[test]
    fn shift_validation_table() {
        let check = |s: DateTime<Utc>, e: DateTime<Utc>, brk: i64, hc: i32| {
            fields(validate_shift_values(s, e, brk, hc, None, None))
        };
        assert!(check(t(9, 0), t(17, 0), 30, 2).is_empty());
        assert_eq!(check(t(17, 0), t(9, 0), 0, 1), ["ends_at"]);
        assert_eq!(check(t(9, 0), t(9, 0), 0, 1), ["ends_at"]);
        // 25 hours
        let long_end = t(9, 0) + chrono::Duration::hours(25);
        assert_eq!(check(t(9, 0), long_end, 0, 1), ["ends_at"]);
        // break longer than the shift, or over 240 minutes
        assert_eq!(check(t(9, 0), t(9, 30), 30, 1), ["unpaid_break_minutes"]);
        assert_eq!(check(t(9, 0), t(17, 0), 241, 1), ["unpaid_break_minutes"]);
        assert_eq!(check(t(9, 0), t(17, 0), -1, 1), ["unpaid_break_minutes"]);
        // headcount bounds
        assert_eq!(check(t(9, 0), t(17, 0), 0, 0), ["headcount"]);
        assert_eq!(check(t(9, 0), t(17, 0), 0, 101), ["headcount"]);
        assert!(check(t(9, 0), t(17, 0), 0, 100).is_empty());
    }

    #[test]
    fn shift_pay_override_is_checked() {
        let bad = PayLineInput {
            role_id: None,
            basis: PayBasis::Hourly,
            amount: Cents(-5),
            unit_label: None,
            commission_bps: None,
            commission_base: None,
            draw: None,
            overtime_eligible: false,
            description: None,
        };
        let errs = fields(validate_shift_values(
            t(9, 0),
            t(17, 0),
            0,
            1,
            Some(&bad),
            None,
        ));
        // The agreement rules can report the same field twice for a negative amount; collapse adjacent repeats.
        let mut errs = errs;
        errs.dedup();
        assert_eq!(errs, ["pay_override.amount"]);
    }

    #[test]
    fn new_shift_defaults_apply() {
        let input = NewShift {
            event_id: None,
            location_id: Uuid::nil(),
            role_id: Uuid::nil(),
            starts_at: t(9, 0),
            ends_at: t(10, 0),
            unpaid_break_minutes: None,
            headcount: None,
            fill_method: None,
            pay_override: None,
            notes: None,
        };
        // Defaults are break 0 and headcount 1, so a one-hour shift is valid.
        assert!(validate_new_shift(&input).is_ok());
    }

    #[test]
    fn publish_ids_bounds() {
        assert!(validate_publish_ids(&[]).is_err());
        assert!(validate_publish_ids(&[Uuid::nil()]).is_ok());
        let many = vec![Uuid::nil(); MAX_PUBLISH_IDS + 1];
        assert!(validate_publish_ids(&many).is_err());
    }

    #[test]
    fn open_slots_never_negative() {
        assert_eq!(open_slots(3, 0), 3);
        assert_eq!(open_slots(3, 2), 1);
        assert_eq!(open_slots(3, 3), 0);
        assert_eq!(open_slots(2, 5), 0);
    }

    #[test]
    fn only_active_and_onboarding_workers_are_scheduled() {
        assert!(can_be_scheduled(WorkerStatus::Active));
        assert!(can_be_scheduled(WorkerStatus::Onboarding));
        assert!(!can_be_scheduled(WorkerStatus::Candidate));
        assert!(!can_be_scheduled(WorkerStatus::Inactive));
        assert!(!can_be_scheduled(WorkerStatus::Terminated));
    }
}
