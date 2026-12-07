//! Feedback notes, one-on-ones and goals (WP-501; FBK-1..5, FBK-7).
//!
//! Pure rules and entity shapes only. Storage, visibility and permissions live in
//! `hrms_store::feedback`. Follows the reference slice in `organization.rs`:
//! entity struct → `New*` input → `Update*` input → `validate_*` fns → tests.
use chrono::{DateTime, Duration, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::Result;
use crate::serde_util::{double_option, trimmed_double_opt, trimmed_opt};
use crate::validate::Validator;
use crate::workers::WorkerType;

/// Longest feedback note body, in characters.
pub const NOTE_BODY_MAX: usize = 10_000;
/// How long the author may edit a feedback note after creating it.
pub const EDIT_WINDOW_HOURS: i64 = 24;
/// Most action items on one one-on-one.
pub const MAX_ACTION_ITEMS: usize = 50;
/// How many manager links are followed when checking a management chain.
pub const MANAGER_CHAIN_MAX: usize = 20;

/// Who may read a feedback note (FBK-2). The access rules are in `hrms_store::feedback`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Visibility {
    /// The author, the author's management chain and HR.
    Private,
    /// As `Private`, and also the worker.
    Shared,
    /// HR and owners only (humans only).
    HrOnly,
}

impl Visibility {
    pub fn as_str(self) -> &'static str {
        match self {
            Visibility::Private => "private",
            Visibility::Shared => "shared",
            Visibility::HrOnly => "hr_only",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "private" => Visibility::Private,
            "shared" => Visibility::Shared,
            "hr_only" => Visibility::HrOnly,
            _ => return None,
        })
    }
}

/// What kind of feedback a note is (FBK-7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoteKind {
    Praise,
    Coaching,
    Observation,
    /// Contractors only.
    ContractorPerformance,
}

impl NoteKind {
    pub fn as_str(self) -> &'static str {
        match self {
            NoteKind::Praise => "praise",
            NoteKind::Coaching => "coaching",
            NoteKind::Observation => "observation",
            NoteKind::ContractorPerformance => "contractor_performance",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "praise" => NoteKind::Praise,
            "coaching" => NoteKind::Coaching,
            "observation" => NoteKind::Observation,
            "contractor_performance" => NoteKind::ContractorPerformance,
            _ => return None,
        })
    }
}

/// Lifecycle of a goal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GoalStatus {
    Active,
    Achieved,
    Dropped,
}

impl GoalStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            GoalStatus::Active => "active",
            GoalStatus::Achieved => "achieved",
            GoalStatus::Dropped => "dropped",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "active" => GoalStatus::Active,
            "achieved" => GoalStatus::Achieved,
            "dropped" => GoalStatus::Dropped,
            _ => return None,
        })
    }
}

/// A piece of feedback about a worker, written by a manager or HR.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FeedbackNote {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub worker_id: Uuid,
    pub author_user_id: Uuid,
    pub kind: NoteKind,
    pub visibility: Visibility,
    pub body: String,
    /// A shift the feedback is about. Checked to exist in the organization on create.
    pub shift_id: Option<Uuid>,
    /// An event the feedback is about. Checked to exist in the organization on create.
    pub event_id: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewFeedbackNote {
    pub kind: NoteKind,
    pub visibility: Visibility,
    pub body: String,
    #[serde(default)]
    pub shift_id: Option<Uuid>,
    #[serde(default)]
    pub event_id: Option<Uuid>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct UpdateFeedbackNote {
    pub kind: Option<NoteKind>,
    pub visibility: Option<Visibility>,
    pub body: Option<String>,
}

/// An item agreed in a one-on-one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActionItem {
    pub text: String,
    /// `"worker"` or `"manager"`.
    pub owner: String,
    #[serde(default)]
    pub due: Option<NaiveDate>,
    #[serde(default)]
    pub done: bool,
}

/// A one-on-one meeting between a manager and a worker.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OneOnOne {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub worker_id: Uuid,
    pub manager_user_id: Uuid,
    pub held_on: NaiveDate,
    pub notes: String,
    /// When true, the worker can read this one-on-one.
    pub shared: bool,
    pub action_items: Vec<ActionItem>,
    pub next_on: Option<NaiveDate>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewOneOnOne {
    pub held_on: NaiveDate,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub shared: bool,
    #[serde(default)]
    pub action_items: Vec<ActionItem>,
    #[serde(default)]
    pub next_on: Option<NaiveDate>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct UpdateOneOnOne {
    pub held_on: Option<NaiveDate>,
    pub notes: Option<String>,
    pub shared: Option<bool>,
    pub action_items: Option<Vec<ActionItem>>,
    /// Absent keeps the date, `null` clears it.
    #[serde(default, deserialize_with = "double_option")]
    pub next_on: Option<Option<NaiveDate>>,
}

/// A goal set for a worker.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Goal {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub worker_id: Uuid,
    pub title: String,
    pub description: Option<String>,
    pub due: Option<NaiveDate>,
    pub status: GoalStatus,
    pub created_by: Uuid,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewGoal {
    pub title: String,
    #[serde(default, deserialize_with = "trimmed_opt")]
    pub description: Option<String>,
    #[serde(default)]
    pub due: Option<NaiveDate>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct UpdateGoal {
    pub title: Option<String>,
    #[serde(default, deserialize_with = "trimmed_double_opt")]
    pub description: Option<Option<String>>,
    #[serde(default, deserialize_with = "double_option")]
    pub due: Option<Option<NaiveDate>>,
    pub status: Option<GoalStatus>,
}

/// A progress update on a goal.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GoalCheckIn {
    pub id: Uuid,
    pub goal_id: Uuid,
    pub author_user_id: Uuid,
    pub note: String,
    /// 0..=100.
    pub progress_percent: i32,
    pub at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewGoalCheckIn {
    pub note: String,
    pub progress_percent: i32,
}

/// What a worker can see of their own feedback (`GET /me/feedback`): shared notes, shared
/// one-on-ones and their own goals.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MyFeedback {
    pub notes: Vec<FeedbackNote>,
    pub one_on_ones: Vec<OneOnOne>,
    pub goals: Vec<Goal>,
}

/// FBK-7: contractor performance notes are for contractors; the other kinds are for employees.
pub fn kind_allowed_for(kind: NoteKind, worker_type: WorkerType) -> bool {
    match kind {
        NoteKind::ContractorPerformance => worker_type == WorkerType::Contractor,
        NoteKind::Praise | NoteKind::Coaching | NoteKind::Observation => {
            worker_type == WorkerType::Employee
        }
    }
}

/// Fails with a `kind` field error when the note kind does not fit the worker's type.
pub fn check_kind_for_worker(kind: NoteKind, worker_type: WorkerType) -> Result<()> {
    let mut v = Validator::new();
    v.check(
        kind_allowed_for(kind, worker_type),
        "kind",
        match kind {
            NoteKind::ContractorPerformance => "is only for contractors",
            _ => "is only for employees",
        },
    );
    v.finish()
}

/// True while the author may still edit a note created at `created_at` (FBK-2 edit window).
pub fn edit_window_open(created_at: DateTime<Utc>, now: DateTime<Utc>) -> bool {
    now - created_at <= Duration::hours(EDIT_WINDOW_HOURS)
}

pub fn validate_new_feedback_note(input: &NewFeedbackNote) -> Result<()> {
    let mut v = Validator::new();
    v.required("body", &input.body, NOTE_BODY_MAX);
    v.finish()
}

pub fn validate_update_feedback_note(input: &UpdateFeedbackNote) -> Result<()> {
    let mut v = Validator::new();
    if let Some(body) = &input.body {
        v.required("body", body, NOTE_BODY_MAX);
    }
    v.finish()
}

pub fn validate_action_items(v: &mut Validator, field: &str, items: &[ActionItem]) {
    v.check(
        items.len() <= MAX_ACTION_ITEMS,
        field,
        &format!("must have at most {MAX_ACTION_ITEMS} items"),
    );
    for (i, item) in items.iter().enumerate() {
        let f = format!("{field}[{i}]");
        v.required(&format!("{f}.text"), &item.text, 500);
        v.check(
            matches!(item.owner.as_str(), "worker" | "manager"),
            &format!("{f}.owner"),
            "must be \"worker\" or \"manager\"",
        );
        if let Some(due) = item.due {
            v.date(&format!("{f}.due"), due);
        }
    }
}

pub fn validate_new_one_on_one(input: &NewOneOnOne) -> Result<()> {
    let mut v = Validator::new();
    v.date("held_on", input.held_on);
    v.optional("notes", Some(input.notes.as_str()), NOTE_BODY_MAX);
    if let Some(next) = input.next_on {
        v.date("next_on", next);
    }
    validate_action_items(&mut v, "action_items", &input.action_items);
    v.finish()
}

pub fn validate_update_one_on_one(input: &UpdateOneOnOne) -> Result<()> {
    let mut v = Validator::new();
    if let Some(held) = input.held_on {
        v.date("held_on", held);
    }
    if let Some(notes) = &input.notes {
        v.optional("notes", Some(notes.as_str()), NOTE_BODY_MAX);
    }
    if let Some(Some(next)) = input.next_on {
        v.date("next_on", next);
    }
    if let Some(items) = &input.action_items {
        validate_action_items(&mut v, "action_items", items);
    }
    v.finish()
}

pub fn validate_new_goal(input: &NewGoal) -> Result<()> {
    let mut v = Validator::new();
    v.required("title", &input.title, 200);
    v.optional("description", input.description.as_deref(), 2000);
    if let Some(due) = input.due {
        v.date("due", due);
    }
    v.finish()
}

pub fn validate_update_goal(input: &UpdateGoal) -> Result<()> {
    let mut v = Validator::new();
    if let Some(title) = &input.title {
        v.required("title", title, 200);
    }
    if let Some(Some(d)) = &input.description {
        v.optional("description", Some(d.as_str()), 2000);
    }
    if let Some(Some(due)) = input.due {
        v.date("due", due);
    }
    v.finish()
}

pub fn validate_new_goal_check_in(input: &NewGoalCheckIn) -> Result<()> {
    let mut v = Validator::new();
    v.required("note", &input.note, 2000);
    v.check(
        (0..=100).contains(&input.progress_percent),
        "progress_percent",
        "must be between 0 and 100",
    );
    v.finish()
}

#[cfg(test)]
mod input_rules_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn unknown_fields_are_rejected() {
        let mut note = json!({"kind": "praise", "visibility": "shared", "body": "Great work"});
        assert!(serde_json::from_value::<NewFeedbackNote>(note.clone()).is_ok());
        note["salary"] = json!(1);
        assert!(serde_json::from_value::<NewFeedbackNote>(note).is_err());
        assert!(serde_json::from_value::<UpdateFeedbackNote>(json!({"x": 1})).is_err());
        assert!(
            serde_json::from_value::<NewOneOnOne>(json!({"held_on": "2026-01-05", "x": 1}))
                .is_err()
        );
        assert!(serde_json::from_value::<UpdateOneOnOne>(json!({"x": 1})).is_err());
        assert!(serde_json::from_value::<NewGoal>(json!({"title": "A", "x": 1})).is_err());
        assert!(serde_json::from_value::<UpdateGoal>(json!({"x": 1})).is_err());
        assert!(
            serde_json::from_value::<NewGoalCheckIn>(
                json!({"note": "a", "progress_percent": 5, "x": 1})
            )
            .is_err()
        );
        let item = json!({"text": "Ship", "owner": "worker", "extra": 1});
        assert!(serde_json::from_value::<ActionItem>(item).is_err());
    }

    #[test]
    fn enum_strings_use_snake_case() {
        assert_eq!(
            serde_json::from_value::<NoteKind>(json!("contractor_performance")).unwrap(),
            NoteKind::ContractorPerformance
        );
        assert_eq!(
            serde_json::from_value::<Visibility>(json!("hr_only")).unwrap(),
            Visibility::HrOnly
        );
        assert_eq!(
            serde_json::from_value::<GoalStatus>(json!("achieved")).unwrap(),
            GoalStatus::Achieved
        );
        assert!(serde_json::from_value::<Visibility>(json!("public")).is_err());
    }

    #[test]
    fn stored_strings_round_trip() {
        for v in [Visibility::Private, Visibility::Shared, Visibility::HrOnly] {
            assert_eq!(Visibility::parse(v.as_str()), Some(v));
        }
        for k in [
            NoteKind::Praise,
            NoteKind::Coaching,
            NoteKind::Observation,
            NoteKind::ContractorPerformance,
        ] {
            assert_eq!(NoteKind::parse(k.as_str()), Some(k));
        }
        for s in [
            GoalStatus::Active,
            GoalStatus::Achieved,
            GoalStatus::Dropped,
        ] {
            assert_eq!(GoalStatus::parse(s.as_str()), Some(s));
        }
        assert_eq!(Visibility::parse("nope"), None);
    }

    #[test]
    fn body_is_trimmed_and_blank_clears_optional_text() {
        let g: NewGoal =
            serde_json::from_value(json!({"title": "A", "description": "   "})).unwrap();
        assert_eq!(g.description, None);
        let u: UpdateGoal = serde_json::from_value(json!({"description": "  x  "})).unwrap();
        assert_eq!(u.description, Some(Some("x".into())));
        let clear: UpdateGoal = serde_json::from_value(json!({"description": null})).unwrap();
        assert_eq!(clear.description, Some(None));
    }

    #[test]
    fn next_on_null_clears_and_absent_keeps() {
        let clear: UpdateOneOnOne = serde_json::from_value(json!({"next_on": null})).unwrap();
        assert_eq!(clear.next_on, Some(None));
        let keep: UpdateOneOnOne = serde_json::from_value(json!({})).unwrap();
        assert_eq!(keep.next_on, None);
        let set: UpdateOneOnOne = serde_json::from_value(json!({"next_on": "2026-02-01"})).unwrap();
        assert_eq!(
            set.next_on,
            Some(Some(NaiveDate::from_ymd_opt(2026, 2, 1).unwrap()))
        );
    }
}

#[cfg(test)]
mod rule_tests {
    use super::*;
    use crate::Error;
    use chrono::TimeZone;

    #[test]
    fn contractor_kind_rule_table() {
        let cases = [
            (NoteKind::Praise, WorkerType::Employee, true),
            (NoteKind::Praise, WorkerType::Contractor, false),
            (NoteKind::Coaching, WorkerType::Employee, true),
            (NoteKind::Coaching, WorkerType::Contractor, false),
            (NoteKind::Observation, WorkerType::Employee, true),
            (NoteKind::Observation, WorkerType::Contractor, false),
            (NoteKind::ContractorPerformance, WorkerType::Employee, false),
            (
                NoteKind::ContractorPerformance,
                WorkerType::Contractor,
                true,
            ),
        ];
        for (kind, wt, ok) in cases {
            assert_eq!(kind_allowed_for(kind, wt), ok, "{kind:?} on {wt:?}");
            assert_eq!(
                check_kind_for_worker(kind, wt).is_ok(),
                ok,
                "{kind:?} on {wt:?}"
            );
        }
        let Err(Error::Validation(errs)) =
            check_kind_for_worker(NoteKind::ContractorPerformance, WorkerType::Employee)
        else {
            panic!("expected a validation error")
        };
        assert_eq!(errs[0].field, "kind");
    }

    #[test]
    fn edit_window_is_24_hours() {
        let created = Utc.with_ymd_and_hms(2026, 3, 1, 9, 0, 0).unwrap();
        let cases = [
            (Duration::zero(), true),
            (Duration::hours(23), true),
            (Duration::hours(24), true),
            (Duration::hours(24) + Duration::seconds(1), false),
            (Duration::days(30), false),
        ];
        for (elapsed, open) in cases {
            assert_eq!(
                edit_window_open(created, created + elapsed),
                open,
                "{elapsed}"
            );
        }
    }

    #[test]
    fn blank_body_is_rejected_and_long_body_too() {
        let blank = NewFeedbackNote {
            kind: NoteKind::Praise,
            visibility: Visibility::Shared,
            body: "   ".into(),
            shift_id: None,
            event_id: None,
        };
        assert!(validate_new_feedback_note(&blank).is_err());
        let long = NewFeedbackNote {
            body: "x".repeat(NOTE_BODY_MAX + 1),
            ..blank.clone()
        };
        assert!(validate_new_feedback_note(&long).is_err());
        let ok = NewFeedbackNote {
            body: "x".repeat(NOTE_BODY_MAX),
            ..blank
        };
        assert!(validate_new_feedback_note(&ok).is_ok());
        assert!(validate_update_feedback_note(&UpdateFeedbackNote::default()).is_ok());
        assert!(
            validate_update_feedback_note(&UpdateFeedbackNote {
                body: Some(String::new()),
                ..Default::default()
            })
            .is_err()
        );
    }

    #[test]
    fn one_on_one_fields_are_checked() {
        let good = NewOneOnOne {
            held_on: NaiveDate::from_ymd_opt(2026, 1, 5).unwrap(),
            notes: "Discussed Q1".into(),
            shared: true,
            action_items: vec![ActionItem {
                text: "Draft plan".into(),
                owner: "worker".into(),
                due: None,
                done: false,
            }],
            next_on: None,
        };
        assert!(validate_new_one_on_one(&good).is_ok());

        let mut bad_owner = good.clone();
        bad_owner.action_items[0].owner = "peer".into();
        let Err(Error::Validation(errs)) = validate_new_one_on_one(&bad_owner) else {
            panic!()
        };
        assert_eq!(errs[0].field, "action_items[0].owner");

        let mut too_many = good.clone();
        too_many.action_items = vec![good.action_items[0].clone(); MAX_ACTION_ITEMS + 1];
        assert!(validate_new_one_on_one(&too_many).is_err());

        let mut blank_text = good.clone();
        blank_text.action_items[0].text = " ".into();
        assert!(validate_new_one_on_one(&blank_text).is_err());

        let mut bad_date = good;
        bad_date.held_on = NaiveDate::from_ymd_opt(1800, 1, 1).unwrap();
        assert!(validate_new_one_on_one(&bad_date).is_err());
    }

    #[test]
    fn goal_and_check_in_rules() {
        assert!(
            validate_new_goal(&NewGoal {
                title: "Close 3 deals".into(),
                description: None,
                due: None,
            })
            .is_ok()
        );
        assert!(
            validate_new_goal(&NewGoal {
                title: "".into(),
                description: None,
                due: None,
            })
            .is_err()
        );
        assert!(validate_update_goal(&UpdateGoal::default()).is_ok());
        assert!(
            validate_update_goal(&UpdateGoal {
                title: Some(" ".into()),
                ..Default::default()
            })
            .is_err()
        );

        for (pct, ok) in [
            (-1, false),
            (0, true),
            (50, true),
            (100, true),
            (101, false),
        ] {
            let c = NewGoalCheckIn {
                note: "Progress".into(),
                progress_percent: pct,
            };
            assert_eq!(validate_new_goal_check_in(&c).is_ok(), ok, "{pct}");
        }
    }
}
