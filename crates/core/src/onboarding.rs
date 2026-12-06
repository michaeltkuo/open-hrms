//! WP-211: onboarding checklists and their tasks (PRD §6.5). Types, inputs and pure rules; no I/O.
//!
//! A checklist is generated when a worker is hired (or an offer is accepted). Its tasks come from
//! `rules::onboarding_requirements` plus one acknowledgement task per required published policy.
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use uuid::Uuid;

use crate::rules::Assignee;
use crate::serde_util::trimmed_opt;
use crate::validate::Validator;
use crate::{Error, FieldError, Result};

/// Open until every required task is done or waived, then complete. Cancelled checklists are kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChecklistStatus {
    Open,
    Complete,
    Cancelled,
}

impl ChecklistStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            ChecklistStatus::Open => "open",
            ChecklistStatus::Complete => "complete",
            ChecklistStatus::Cancelled => "cancelled",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "open" => ChecklistStatus::Open,
            "complete" => ChecklistStatus::Complete,
            "cancelled" => ChecklistStatus::Cancelled,
            _ => return None,
        })
    }
}

/// What a task asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskKind {
    /// Fill in a form (answers are validated against it).
    Form,
    /// Attach a document already on file for the worker.
    Upload,
    /// Acknowledge a published policy (completed by the policies module only).
    Acknowledgement,
    /// Employer-side step, usually a form the admin fills in (I-9 section 2, E-Verify).
    Employer,
    /// Added by hand with `add_task`.
    Custom,
}

impl TaskKind {
    pub fn as_str(self) -> &'static str {
        match self {
            TaskKind::Form => "form",
            TaskKind::Upload => "upload",
            TaskKind::Acknowledgement => "acknowledgement",
            TaskKind::Employer => "employer",
            TaskKind::Custom => "custom",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "form" => TaskKind::Form,
            "upload" => TaskKind::Upload,
            "acknowledgement" => TaskKind::Acknowledgement,
            "employer" => TaskKind::Employer,
            "custom" => TaskKind::Custom,
            _ => return None,
        })
    }
}

/// Open until completed or waived.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    Open,
    Done,
    Waived,
}

impl TaskStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            TaskStatus::Open => "open",
            TaskStatus::Done => "done",
            TaskStatus::Waived => "waived",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "open" => TaskStatus::Open,
            "done" => TaskStatus::Done,
            "waived" => TaskStatus::Waived,
            _ => return None,
        })
    }
}

/// The stored assignee string for a rules assignee.
pub fn assignee_str(a: Assignee) -> &'static str {
    match a {
        Assignee::Worker => "worker",
        Assignee::Employer => "employer",
    }
}

/// Parses a stored assignee string.
pub fn parse_assignee(s: &str) -> Option<Assignee> {
    Some(match s {
        "worker" => Assignee::Worker,
        "employer" => Assignee::Employer,
        _ => return None,
    })
}

/// An onboarding checklist for one worker. `tasks` is in position order; readers fill it in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Checklist {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub worker_id: Uuid,
    pub status: ChecklistStatus,
    pub start_date: NaiveDate,
    /// Two-letter state the rules were chosen for (the home location's, else the employer's).
    pub state: String,
    pub created_by: Uuid,
    pub created_at: DateTime<Utc>,
    pub completed_at: Option<DateTime<Utc>>,
    pub tasks: Vec<Task>,
}

/// One item on a checklist. Form answers are never part of this struct (see `get_task_answers`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Task {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub checklist_id: Uuid,
    pub worker_id: Uuid,
    pub position: i64,
    /// Stable key: the requirement key (e.g. "w4"), "policy:<id>" or "custom:<id>".
    pub key: String,
    pub title: String,
    pub kind: TaskKind,
    pub assignee: Assignee,
    pub required: bool,
    pub due_date: Option<NaiveDate>,
    /// The form to fill in, when the task has one.
    pub form_key: Option<String>,
    pub policy_id: Option<Uuid>,
    pub document_id: Option<Uuid>,
    pub status: TaskStatus,
    pub completed_by: Option<Uuid>,
    pub completed_at: Option<DateTime<Utc>>,
    pub note: Option<String>,
    /// Where the rule comes from (a statute, form or document reference).
    pub source: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// One row of the admin's open-checklists list.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChecklistSummary {
    pub checklist_id: Uuid,
    pub worker_id: Uuid,
    pub worker_name: String,
    pub start_date: NaiveDate,
    pub status: ChecklistStatus,
    /// Tasks that are done or waived.
    pub done: i64,
    pub total: i64,
    /// Open required tasks whose due date has passed.
    pub overdue: i64,
}

/// Body of `POST /workers/{id}/onboarding`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewChecklist {
    pub start_date: NaiveDate,
}

/// Body of `POST /onboarding/{checklist_id}/tasks`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewTask {
    pub title: String,
    pub assignee: Assignee,
    #[serde(default)]
    pub due_date: Option<NaiveDate>,
    /// Defaults to true.
    #[serde(default)]
    pub required: Option<bool>,
}

/// Body of `POST /onboarding-tasks/{id}/complete`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompleteTask {
    /// Form answers, for form and employer tasks that have a form.
    #[serde(default)]
    pub answers: Option<Map<String, Value>>,
    /// The document on file, for upload tasks.
    #[serde(default)]
    pub document_id: Option<Uuid>,
    /// Must be true for forms that carry an attestation.
    #[serde(default)]
    pub attest: Option<bool>,
    #[serde(default, deserialize_with = "trimmed_opt")]
    pub note: Option<String>,
}

/// Body of `POST /onboarding-tasks/{id}/waive`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WaiveTask {
    pub note: String,
}

/// Maximum length of a task title.
pub const TITLE_MAX: usize = 200;
/// Maximum length of a note on a completed or waived task.
pub const NOTE_MAX: usize = 1000;

/// Checks a checklist start date.
pub fn validate_new_checklist(input: &NewChecklist) -> Result<()> {
    let mut v = Validator::new();
    v.date("start_date", input.start_date);
    v.finish()
}

/// Checks a new custom task.
pub fn validate_new_task(input: &NewTask) -> Result<()> {
    let mut v = Validator::new();
    v.required("title", &input.title, TITLE_MAX);
    v.finish()
}

/// Checks the note on a completed task.
pub fn validate_complete_task(input: &CompleteTask) -> Result<()> {
    let mut v = Validator::new();
    v.optional("note", input.note.as_deref(), NOTE_MAX);
    v.finish()
}

/// Checks the note on a waived task. A waiver always needs a reason.
pub fn validate_waive(note: &str) -> Result<()> {
    let mut v = Validator::new();
    v.required("note", note, NOTE_MAX);
    v.finish()
}

/// True when a task is no longer open.
pub fn is_closed(status: TaskStatus) -> bool {
    status != TaskStatus::Open
}

/// True when the checklist has no open required task left: it can be marked complete.
pub fn all_required_closed(tasks: &[Task]) -> bool {
    tasks.iter().all(|t| !t.required || is_closed(t.status))
}

/// True when an open task is past its due date on `today`.
pub fn is_overdue(task: &Task, today: NaiveDate) -> bool {
    task.status == TaskStatus::Open && task.required && task.due_date.is_some_and(|d| d < today)
}

/// The error for a task that cannot be completed by a person directly.
pub fn acknowledgement_error() -> Error {
    Error::Validation(vec![FieldError::new("task", "acknowledge the policy")])
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    fn task(status: TaskStatus, required: bool, due: Option<NaiveDate>) -> Task {
        let t = Utc.with_ymd_and_hms(2026, 1, 1, 0, 0, 0).unwrap();
        Task {
            id: Uuid::nil(),
            organization_id: Uuid::nil(),
            checklist_id: Uuid::nil(),
            worker_id: Uuid::nil(),
            position: 0,
            key: "k".into(),
            title: "t".into(),
            kind: TaskKind::Form,
            assignee: Assignee::Worker,
            required,
            due_date: due,
            form_key: None,
            policy_id: None,
            document_id: None,
            status,
            completed_by: None,
            completed_at: None,
            note: None,
            source: None,
            created_at: t,
            updated_at: t,
        }
    }

    #[test]
    fn enums_round_trip() {
        for s in ["open", "complete", "cancelled"] {
            assert_eq!(ChecklistStatus::parse(s).unwrap().as_str(), s);
        }
        for s in ["form", "upload", "acknowledgement", "employer", "custom"] {
            assert_eq!(TaskKind::parse(s).unwrap().as_str(), s);
        }
        for s in ["open", "done", "waived"] {
            assert_eq!(TaskStatus::parse(s).unwrap().as_str(), s);
        }
        assert!(TaskKind::parse("nope").is_none());
        assert_eq!(parse_assignee("employer"), Some(Assignee::Employer));
        assert_eq!(assignee_str(Assignee::Worker), "worker");
    }

    #[test]
    fn completion_ignores_optional_and_optional_tasks() {
        let tasks = vec![
            task(TaskStatus::Done, true, None),
            task(TaskStatus::Open, false, None),
            task(TaskStatus::Waived, true, None),
        ];
        assert!(all_required_closed(&tasks));
        let open = vec![task(TaskStatus::Open, true, None)];
        assert!(!all_required_closed(&open));
    }

    #[test]
    fn overdue_only_when_open_required_and_past_due() {
        let today = d(2026, 3, 10);
        assert!(is_overdue(
            &task(TaskStatus::Open, true, Some(d(2026, 3, 9))),
            today
        ));
        assert!(!is_overdue(
            &task(TaskStatus::Open, true, Some(today)),
            today
        ));
        assert!(!is_overdue(
            &task(TaskStatus::Done, true, Some(d(2026, 3, 1))),
            today
        ));
        assert!(!is_overdue(
            &task(TaskStatus::Open, false, Some(d(2026, 3, 1))),
            today
        ));
        assert!(!is_overdue(&task(TaskStatus::Open, true, None), today));
    }

    #[test]
    fn title_and_note_rules() {
        assert!(
            validate_new_task(&NewTask {
                title: "  ".into(),
                assignee: Assignee::Employer,
                due_date: None,
                required: None,
            })
            .is_err()
        );
        assert!(validate_waive("   ").is_err());
        assert!(validate_waive("Covered by prior I-9").is_ok());
        assert!(
            validate_complete_task(&CompleteTask {
                note: Some("x".repeat(NOTE_MAX + 1)),
                ..Default::default()
            })
            .is_err()
        );
    }

    #[test]
    fn start_date_range_is_checked() {
        assert!(
            validate_new_checklist(&NewChecklist {
                start_date: d(2026, 5, 4)
            })
            .is_ok()
        );
        assert!(
            validate_new_checklist(&NewChecklist {
                start_date: d(1800, 1, 1)
            })
            .is_err()
        );
    }
}
