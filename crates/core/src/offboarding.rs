//! WP-505: offboarding (OFF-1..6). Separation types, the default task list per worker type and state,
//! and input validation. Pure rules and plain data; no I/O.
//!
//! Separation notices come from the jurisdiction tables in `rules` (WP-201), never hard-coded here.
use chrono::{DateTime, Days, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::Result;
use crate::rules;
use crate::serde_util::trimmed_opt;
use crate::validate::Validator;
use crate::workers::WorkerType;

/// Why the worker is leaving. Stored as snake_case text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Separation {
    Voluntary,
    Involuntary,
    EndOfContract,
    Retirement,
    Death,
    Other,
}

impl Separation {
    /// The snake_case name stored in the database.
    pub fn as_str(self) -> &'static str {
        match self {
            Separation::Voluntary => "voluntary",
            Separation::Involuntary => "involuntary",
            Separation::EndOfContract => "end_of_contract",
            Separation::Retirement => "retirement",
            Separation::Death => "death",
            Separation::Other => "other",
        }
    }

    /// Parses the stored name. `None` for anything else.
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "voluntary" => Separation::Voluntary,
            "involuntary" => Separation::Involuntary,
            "end_of_contract" => Separation::EndOfContract,
            "retirement" => Separation::Retirement,
            "death" => Separation::Death,
            "other" => Separation::Other,
            _ => return None,
        })
    }

    /// The `reason_code` of the termination personnel action requested for this separation.
    pub fn reason_code(self) -> &'static str {
        match self {
            Separation::Voluntary => "voluntary_resignation",
            Separation::Involuntary => "involuntary_termination",
            Separation::EndOfContract => "end_of_contract",
            Separation::Retirement => "retirement",
            Separation::Death => "death",
            Separation::Other => "other_separation",
        }
    }
}

/// Offboarding lifecycle. `Open` until every required task is finished.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OffboardingStatus {
    Open,
    Complete,
    Cancelled,
}

impl OffboardingStatus {
    /// The snake_case name stored in the database.
    pub fn as_str(self) -> &'static str {
        match self {
            OffboardingStatus::Open => "open",
            OffboardingStatus::Complete => "complete",
            OffboardingStatus::Cancelled => "cancelled",
        }
    }

    /// Parses the stored name. `None` for anything else.
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "open" => OffboardingStatus::Open,
            "complete" => OffboardingStatus::Complete,
            "cancelled" => OffboardingStatus::Cancelled,
            _ => return None,
        })
    }
}

/// State of one offboarding task.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    Open,
    Done,
    Waived,
}

impl TaskStatus {
    /// The snake_case name stored in the database.
    pub fn as_str(self) -> &'static str {
        match self {
            TaskStatus::Open => "open",
            TaskStatus::Done => "done",
            TaskStatus::Waived => "waived",
        }
    }

    /// Parses the stored name. `None` for anything else.
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "open" => TaskStatus::Open,
            "done" => TaskStatus::Done,
            "waived" => TaskStatus::Waived,
            _ => return None,
        })
    }
}

/// Who a task is assigned to. Stored as snake_case text.
pub const ASSIGNEES: &[&str] = &["employer", "worker", "manager"];

/// One offboarding case for a worker.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Offboarding {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub worker_id: Uuid,
    /// The termination personnel action requested (or linked) for this offboarding.
    pub personnel_action_id: Option<Uuid>,
    pub separation: Separation,
    /// Free text from HR. Internal: workers never see it through `/me`.
    pub reason: String,
    pub notice_date: Option<NaiveDate>,
    pub last_day: NaiveDate,
    pub rehire_eligible: Option<bool>,
    pub status: OffboardingStatus,
    pub created_by: Uuid,
    pub created_at: DateTime<Utc>,
    pub completed_at: Option<DateTime<Utc>>,
}

/// One checklist item of an offboarding.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OffboardingTask {
    pub id: Uuid,
    pub offboarding_id: Uuid,
    /// Stable key, e.g. "final_pay". Required-ness is decided by `is_required_key`.
    pub key: String,
    pub title: String,
    /// "employer", "worker" or "manager".
    pub assignee: String,
    pub due_on: Option<NaiveDate>,
    pub status: TaskStatus,
    pub note: Option<String>,
    pub completed_by: Option<Uuid>,
    pub completed_at: Option<DateTime<Utc>>,
    pub position: i64,
}

/// An offboarding with its full task list (HR view).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OffboardingDetail {
    #[serde(flatten)]
    pub offboarding: Offboarding,
    pub tasks: Vec<OffboardingTask>,
}

/// The self-service view of an offboarding (`/me/offboarding`): the worker's own tasks only, without
/// the internal reason, notice date or rehire flag.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkerOffboarding {
    pub id: Uuid,
    pub last_day: NaiveDate,
    pub status: OffboardingStatus,
    pub completed_at: Option<DateTime<Utc>>,
    /// Only tasks assigned to `worker`.
    pub tasks: Vec<OffboardingTask>,
}

/// Input for starting an offboarding (`POST /workers/{id}/offboarding`).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewOffboarding {
    pub separation: Separation,
    /// Required, at most 2000 characters.
    #[serde(deserialize_with = "trimmed_opt", default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub notice_date: Option<NaiveDate>,
    pub last_day: NaiveDate,
    #[serde(default)]
    pub rehire_eligible: Option<bool>,
    /// An existing termination action for this worker to link instead of requesting a new one.
    #[serde(default)]
    pub personnel_action_id: Option<Uuid>,
}

/// Input for waiving a task (`POST /offboarding-tasks/{id}/waive`). The note says why.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WaiveTask {
    /// Required, at most 1000 characters.
    pub note: String,
}

/// Whether a default task must be finished before the offboarding completes. Optional tasks
/// (`exit_interview`) may still be finished or waived after completion.
pub fn is_required_key(key: &str) -> bool {
    key != "exit_interview"
}

/// Days after the last day for each default task's due date (`None` = due on the last day).
fn due_offset(key: &str) -> u64 {
    match key {
        "final_pay" => 7,
        "cobra_notice" => 14,
        "separation_notice" => 3,
        "final_payment" => 30,
        _ => 0,
    }
}

/// The task list for a worker type and state. Keys, titles and assignees are fixed; due dates are
/// computed from `last_day`. The separation notice comes from the state's rules table (employees only).
///
/// Returns `(key, title, assignee, due_on)` in display order.
pub fn default_tasks(
    worker_type: WorkerType,
    state: &str,
    last_day: NaiveDate,
) -> Vec<(&'static str, String, &'static str, Option<NaiveDate>)> {
    let due = |key: &str| last_day.checked_add_days(Days::new(due_offset(key)));
    match worker_type {
        WorkerType::Employee => {
            let mut tasks: Vec<(&'static str, String, &'static str, Option<NaiveDate>)> = vec![
                (
                    "final_timesheet",
                    "Final timesheet".into(),
                    "manager",
                    due("final_timesheet"),
                ),
                (
                    "final_pay",
                    "Final paycheck".into(),
                    "employer",
                    due("final_pay"),
                ),
                (
                    "equipment_return",
                    "Return equipment".into(),
                    "worker",
                    due("equipment_return"),
                ),
                (
                    "access_removal",
                    "Remove system access".into(),
                    "employer",
                    due("access_removal"),
                ),
                (
                    "exit_interview",
                    "Exit interview (optional)".into(),
                    "employer",
                    due("exit_interview"),
                ),
                (
                    "cobra_notice",
                    "COBRA notice".into(),
                    "employer",
                    due("cobra_notice"),
                ),
            ];
            if let Some(notice) = separation_notice_for(state) {
                tasks.push((
                    "separation_notice",
                    notice,
                    "employer",
                    due("separation_notice"),
                ));
            }
            tasks
        }
        WorkerType::Contractor => vec![
            (
                "agreement_end",
                "End contractor agreement".into(),
                "employer",
                due("agreement_end"),
            ),
            (
                "final_payment",
                "Final contractor payment".into(),
                "employer",
                due("final_payment"),
            ),
            (
                "materials_return",
                "Return materials".into(),
                "worker",
                due("materials_return"),
            ),
            (
                "access_removal",
                "Remove system access".into(),
                "employer",
                due("access_removal"),
            ),
        ],
    }
}

/// The note stored with a default task, when it needs one.
pub fn default_note(key: &str) -> Option<&'static str> {
    match key {
        "final_pay" => Some(
            "v0.5 uses last day + 7 days as the due date; confirm against the next regular pay date",
        ),
        "cobra_notice" => Some("usually sent by the benefits provider"),
        _ => None,
    }
}

/// The separation notice the state's rules table requires, if any. Federal rules have none.
fn separation_notice_for(state: &str) -> Option<String> {
    let j = rules::jurisdictions()
        .into_iter()
        .find(|j| j.code.eq_ignore_ascii_case(state))?;
    let notice = j.separation_notice.as_ref()?;
    let name = match j.code.to_ascii_uppercase().as_str() {
        "GA" => "Georgia".to_string(),
        other => other.to_string(),
    };
    Some(format!("{name} separation notice ({})", notice.form))
}

/// Validates a new offboarding: reason required; notice date (if any) on or before the last day.
pub fn validate_new_offboarding(input: &NewOffboarding) -> Result<()> {
    let mut v = Validator::new();
    match &input.reason {
        Some(r) => v.required("reason", r, 2000),
        None => v.error("reason", "is required"),
    }
    v.date("last_day", input.last_day);
    if let Some(d) = input.notice_date {
        v.date("notice_date", d);
        v.check(
            d <= input.last_day,
            "notice_date",
            "must be on or before the last day",
        );
    }
    v.finish()
}

/// Validates a waiver note.
pub fn validate_waive_task(input: &WaiveTask) -> Result<()> {
    let mut v = Validator::new();
    v.required("note", &input.note, 1000);
    v.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> NaiveDate {
        s.parse().unwrap()
    }

    fn keys(
        tasks: &[(&'static str, String, &'static str, Option<NaiveDate>)],
    ) -> Vec<&'static str> {
        tasks.iter().map(|t| t.0).collect()
    }

    #[test]
    fn default_task_table() {
        let last = d("2026-03-10");
        // (worker type, state, expected (key, assignee, due))
        type Expected = Vec<(&'static str, &'static str, &'static str)>;
        let cases: Vec<(WorkerType, &str, Expected)> = vec![
            (
                WorkerType::Employee,
                "FL",
                vec![
                    ("final_timesheet", "manager", "2026-03-10"),
                    ("final_pay", "employer", "2026-03-17"),
                    ("equipment_return", "worker", "2026-03-10"),
                    ("access_removal", "employer", "2026-03-10"),
                    ("exit_interview", "employer", "2026-03-10"),
                    ("cobra_notice", "employer", "2026-03-24"),
                ],
            ),
            (
                WorkerType::Employee,
                "ga",
                vec![
                    ("final_timesheet", "manager", "2026-03-10"),
                    ("final_pay", "employer", "2026-03-17"),
                    ("equipment_return", "worker", "2026-03-10"),
                    ("access_removal", "employer", "2026-03-10"),
                    ("exit_interview", "employer", "2026-03-10"),
                    ("cobra_notice", "employer", "2026-03-24"),
                    ("separation_notice", "employer", "2026-03-13"),
                ],
            ),
            (
                WorkerType::Contractor,
                "GA",
                vec![
                    ("agreement_end", "employer", "2026-03-10"),
                    ("final_payment", "employer", "2026-04-09"),
                    ("materials_return", "worker", "2026-03-10"),
                    ("access_removal", "employer", "2026-03-10"),
                ],
            ),
        ];
        for (wt, state, expected) in cases {
            let got = default_tasks(wt, state, last);
            let got: Vec<(&str, &str, String)> = got
                .iter()
                .map(|(k, _, a, due)| (*k, *a, due.unwrap().to_string()))
                .collect();
            let want: Vec<(&str, &str, String)> = expected
                .iter()
                .map(|(k, a, d)| (*k, *a, d.to_string()))
                .collect();
            assert_eq!(got, want, "{wt:?} in {state}");
        }
    }

    #[test]
    fn georgia_separation_notice_uses_rules_and_title() {
        let last = d("2026-03-10");
        let tasks = default_tasks(WorkerType::Employee, "GA", last);
        let notice = tasks.iter().find(|t| t.0 == "separation_notice").unwrap();
        assert_eq!(notice.1, "Georgia separation notice (DOL-800)");
        assert_eq!(notice.3, Some(d("2026-03-13")));
        // Contractors never get the employee separation notice, even in Georgia.
        let c = default_tasks(WorkerType::Contractor, "GA", last);
        assert!(!keys(&c).contains(&"separation_notice"));
        // Florida has no separation notice rule.
        let fl = default_tasks(WorkerType::Employee, "FL", last);
        assert!(!keys(&fl).contains(&"separation_notice"));
    }

    #[test]
    fn required_and_notes() {
        assert!(is_required_key("final_pay"));
        assert!(!is_required_key("exit_interview"));
        assert!(
            default_note("cobra_notice")
                .unwrap()
                .contains("benefits provider")
        );
        assert!(default_note("final_pay").unwrap().contains("last day + 7"));
        assert_eq!(default_note("access_removal"), None);
    }

    #[test]
    fn separation_round_trips() {
        for s in [
            Separation::Voluntary,
            Separation::Involuntary,
            Separation::EndOfContract,
            Separation::Retirement,
            Separation::Death,
            Separation::Other,
        ] {
            assert_eq!(Separation::parse(s.as_str()), Some(s));
        }
        assert_eq!(Separation::parse("fired"), None);
    }

    fn input(reason: Option<&str>, last: &str, notice: Option<&str>) -> NewOffboarding {
        NewOffboarding {
            separation: Separation::Voluntary,
            reason: reason.map(String::from),
            notice_date: notice.map(d),
            last_day: d(last),
            rehire_eligible: None,
            personnel_action_id: None,
        }
    }

    #[test]
    fn validation_rules() {
        assert!(validate_new_offboarding(&input(Some("moving"), "2026-03-10", None)).is_ok());
        assert!(
            validate_new_offboarding(&input(Some("moving"), "2026-03-10", Some("2026-03-01")))
                .is_ok()
        );
        for bad in [
            input(None, "2026-03-10", None),
            input(Some("   "), "2026-03-10", None),
            input(Some("moving"), "2026-03-10", Some("2026-03-11")),
        ] {
            assert!(
                matches!(
                    validate_new_offboarding(&bad),
                    Err(crate::Error::Validation(_))
                ),
                "{bad:?}"
            );
        }
        assert!(
            validate_waive_task(&WaiveTask {
                note: "Not applicable".into()
            })
            .is_ok()
        );
        assert!(validate_waive_task(&WaiveTask { note: "".into() }).is_err());
    }
}
