//! Personnel actions (WP-104, PRD §6.13 PA-1, PA-2, PA-5): every employment change is a dated, approved record.
//!
//! Rules that depend on the action type live in `validate_new_action`. The store applies the
//! `EmploymentChange` of an approved action through `workers::apply_employment_change`.
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::Result;
use crate::validate::Validator;
use crate::workers::{EmploymentChange, WorkerStatus};

/// What kind of employment change an action makes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionType {
    Hire,
    Rehire,
    PayChange,
    RoleChange,
    Promotion,
    Transfer,
    ManagerChange,
    TypeChange,
    LeaveStart,
    LeaveReturn,
    Termination,
    ProfileChange,
}

impl ActionType {
    /// The snake_case name stored in the database.
    pub fn as_str(self) -> &'static str {
        match self {
            ActionType::Hire => "hire",
            ActionType::Rehire => "rehire",
            ActionType::PayChange => "pay_change",
            ActionType::RoleChange => "role_change",
            ActionType::Promotion => "promotion",
            ActionType::Transfer => "transfer",
            ActionType::ManagerChange => "manager_change",
            ActionType::TypeChange => "type_change",
            ActionType::LeaveStart => "leave_start",
            ActionType::LeaveReturn => "leave_return",
            ActionType::Termination => "termination",
            ActionType::ProfileChange => "profile_change",
        }
    }

    /// Parses the database name. `None` for unknown names.
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "hire" => ActionType::Hire,
            "rehire" => ActionType::Rehire,
            "pay_change" => ActionType::PayChange,
            "role_change" => ActionType::RoleChange,
            "promotion" => ActionType::Promotion,
            "transfer" => ActionType::Transfer,
            "manager_change" => ActionType::ManagerChange,
            "type_change" => ActionType::TypeChange,
            "leave_start" => ActionType::LeaveStart,
            "leave_return" => ActionType::LeaveReturn,
            "termination" => ActionType::Termination,
            "profile_change" => ActionType::ProfileChange,
            _ => return None,
        })
    }
}

/// Lifecycle of an action: `Pending` → `Approved` (→ `Applied` when due) or `Rejected`; `Pending` → `Cancelled`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionStatus {
    Pending,
    Approved,
    Rejected,
    Applied,
    Cancelled,
}

impl ActionStatus {
    /// The snake_case name stored in the database.
    pub fn as_str(self) -> &'static str {
        match self {
            ActionStatus::Pending => "pending",
            ActionStatus::Approved => "approved",
            ActionStatus::Rejected => "rejected",
            ActionStatus::Applied => "applied",
            ActionStatus::Cancelled => "cancelled",
        }
    }

    /// Parses the database name. `None` for unknown names.
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "pending" => ActionStatus::Pending,
            "approved" => ActionStatus::Approved,
            "rejected" => ActionStatus::Rejected,
            "applied" => ActionStatus::Applied,
            "cancelled" => ActionStatus::Cancelled,
            _ => return None,
        })
    }
}

/// A dated, approved employment change.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PersonnelAction {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub worker_id: Uuid,
    pub action_type: ActionType,
    pub effective_date: NaiveDate,
    /// Required, at most 50 characters, e.g. "merit", "relocation", "voluntary_resignation".
    pub reason_code: String,
    /// At most 4000 characters.
    pub notes: Option<String>,
    /// What to apply. May be empty for `PayChange` and `RoleChange` in v0.1.
    pub change: EmploymentChange,
    pub status: ActionStatus,
    pub requested_by: Uuid,
    /// The user who decided the action (approved or rejected it).
    pub approved_by: Option<Uuid>,
    pub decided_at: Option<DateTime<Utc>>,
    pub applied_at: Option<DateTime<Utc>>,
    pub decision_note: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Input for `request_action`.
#[derive(Debug, Clone, Deserialize)]
pub struct NewPersonnelAction {
    pub worker_id: Uuid,
    pub action_type: ActionType,
    pub effective_date: NaiveDate,
    pub reason_code: String,
    pub notes: Option<String>,
    #[serde(default)]
    pub change: EmploymentChange,
}

/// Input for `approve_action`, `reject_action`. Rejection requires `decision_note`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct DecisionInput {
    pub decision_note: Option<String>,
}

/// Fills the status implied by the action type: `LeaveStart` sets `Inactive`, `LeaveReturn` sets `Active`.
/// Call after `validate_new_action`, which has already rejected any other status for these types.
pub fn normalize_change(action_type: ActionType, mut change: EmploymentChange) -> EmploymentChange {
    match action_type {
        ActionType::LeaveStart => change.status = Some(WorkerStatus::Inactive),
        ActionType::LeaveReturn => change.status = Some(WorkerStatus::Active),
        _ => {}
    }
    change
}

/// Type-specific rules (see WP-104). Lists every failing field.
pub fn validate_new_action(input: &NewPersonnelAction) -> Result<()> {
    let mut v = Validator::new();
    v.required("reason_code", &input.reason_code, 50);
    v.optional("notes", input.notes.as_deref(), 4000);
    let c = &input.change;
    match input.action_type {
        ActionType::Termination => {
            v.check(
                c.status == Some(WorkerStatus::Terminated),
                "change.status",
                "must be terminated for a termination",
            );
            match c.end_date {
                Some(Some(end)) => v.check(
                    end <= input.effective_date,
                    "change.end_date",
                    "must be on or before the effective date",
                ),
                _ => v.error("change.end_date", "is required for a termination"),
            }
        }
        ActionType::TypeChange => v.check(
            c.worker_type.is_some(),
            "change.worker_type",
            "is required for a type change",
        ),
        ActionType::Transfer => v.check(
            c.legal_employer_id.is_some()
                || c.home_location_id.is_some()
                || c.department_id.is_some(),
            "change",
            "a transfer must set a legal employer, home location or department",
        ),
        ActionType::ManagerChange => v.check(
            c.manager_id.is_some(),
            "change.manager_id",
            "is required for a manager change",
        ),
        ActionType::LeaveStart => v.check(
            matches!(c.status, None | Some(WorkerStatus::Inactive)),
            "change.status",
            "must be inactive for a leave start",
        ),
        ActionType::LeaveReturn => v.check(
            matches!(c.status, None | Some(WorkerStatus::Active)),
            "change.status",
            "must be active for a leave return",
        ),
        ActionType::Hire | ActionType::Rehire => {
            v.check(
                c.status == Some(WorkerStatus::Active),
                "change.status",
                "must be active for a hire",
            );
            v.check(
                matches!(c.start_date, Some(Some(_))),
                "change.start_date",
                "is required for a hire",
            );
        }
        ActionType::PayChange
        | ActionType::RoleChange
        | ActionType::Promotion
        | ActionType::ProfileChange => {}
    }
    v.finish()
}

/// Decision notes: required for rejection, optional for approval. At most 4000 characters.
pub fn validate_decision(input: &DecisionInput, require_note: bool) -> Result<()> {
    let mut v = Validator::new();
    let note = input.decision_note.as_deref();
    if require_note {
        v.required("decision_note", note.unwrap_or(""), 4000);
    } else {
        v.optional("decision_note", note, 4000);
    }
    v.finish()
}

/// True when an approved action takes effect on or before `today`.
pub fn is_due(effective_date: NaiveDate, today: NaiveDate) -> bool {
    effective_date <= today
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Error;
    use crate::workers::WorkerType;

    fn day(s: &str) -> NaiveDate {
        s.parse().unwrap()
    }

    fn action(action_type: ActionType, change: EmploymentChange) -> NewPersonnelAction {
        NewPersonnelAction {
            worker_id: Uuid::nil(),
            action_type,
            effective_date: day("2026-03-01"),
            reason_code: "merit".into(),
            notes: None,
            change,
        }
    }

    /// Field names reported for an input; empty when valid.
    fn failing(input: &NewPersonnelAction) -> Vec<String> {
        match validate_new_action(input) {
            Ok(()) => vec![],
            Err(Error::Validation(errs)) => errs.into_iter().map(|e| e.field).collect(),
            Err(e) => panic!("unexpected error {e:?}"),
        }
    }

    #[test]
    fn type_names_round_trip() {
        for t in [
            ActionType::Hire,
            ActionType::Rehire,
            ActionType::PayChange,
            ActionType::RoleChange,
            ActionType::Promotion,
            ActionType::Transfer,
            ActionType::ManagerChange,
            ActionType::TypeChange,
            ActionType::LeaveStart,
            ActionType::LeaveReturn,
            ActionType::Termination,
            ActionType::ProfileChange,
        ] {
            assert_eq!(ActionType::parse(t.as_str()), Some(t));
        }
        assert_eq!(ActionType::parse("bogus"), None);
    }

    #[test]
    fn status_names_round_trip() {
        for s in [
            ActionStatus::Pending,
            ActionStatus::Approved,
            ActionStatus::Rejected,
            ActionStatus::Applied,
            ActionStatus::Cancelled,
        ] {
            assert_eq!(ActionStatus::parse(s.as_str()), Some(s));
        }
        assert_eq!(ActionStatus::parse("bogus"), None);
    }

    #[test]
    fn termination_needs_status_and_end_date_not_after_effective() {
        let ok = EmploymentChange {
            status: Some(WorkerStatus::Terminated),
            end_date: Some(Some(day("2026-02-28"))),
            ..Default::default()
        };
        assert!(failing(&action(ActionType::Termination, ok)).is_empty());

        let same_day = EmploymentChange {
            status: Some(WorkerStatus::Terminated),
            end_date: Some(Some(day("2026-03-01"))),
            ..Default::default()
        };
        assert!(failing(&action(ActionType::Termination, same_day)).is_empty());

        let late = EmploymentChange {
            status: Some(WorkerStatus::Terminated),
            end_date: Some(Some(day("2026-03-02"))),
            ..Default::default()
        };
        assert_eq!(
            failing(&action(ActionType::Termination, late)),
            ["change.end_date"]
        );

        let missing = EmploymentChange {
            status: Some(WorkerStatus::Terminated),
            ..Default::default()
        };
        assert_eq!(
            failing(&action(ActionType::Termination, missing)),
            ["change.end_date"]
        );

        let wrong_status = EmploymentChange {
            status: Some(WorkerStatus::Inactive),
            end_date: Some(Some(day("2026-02-28"))),
            ..Default::default()
        };
        assert_eq!(
            failing(&action(ActionType::Termination, wrong_status)),
            ["change.status"]
        );
    }

    #[test]
    fn type_change_needs_worker_type() {
        assert_eq!(
            failing(&action(ActionType::TypeChange, EmploymentChange::default())),
            ["change.worker_type"]
        );
        let ok = EmploymentChange {
            worker_type: Some(WorkerType::Contractor),
            ..Default::default()
        };
        assert!(failing(&action(ActionType::TypeChange, ok)).is_empty());
    }

    #[test]
    fn transfer_needs_a_location_employer_or_department() {
        assert_eq!(
            failing(&action(ActionType::Transfer, EmploymentChange::default())),
            ["change"]
        );
        let ok = EmploymentChange {
            department_id: Some(None),
            ..Default::default()
        };
        assert!(failing(&action(ActionType::Transfer, ok)).is_empty());
        let ok = EmploymentChange {
            legal_employer_id: Some(Uuid::now_v7()),
            ..Default::default()
        };
        assert!(failing(&action(ActionType::Transfer, ok)).is_empty());
    }

    #[test]
    fn manager_change_needs_manager() {
        assert_eq!(
            failing(&action(
                ActionType::ManagerChange,
                EmploymentChange::default()
            )),
            ["change.manager_id"]
        );
        let ok = EmploymentChange {
            manager_id: Some(None),
            ..Default::default()
        };
        assert!(failing(&action(ActionType::ManagerChange, ok)).is_empty());
    }

    #[test]
    fn leave_status_is_fixed_by_type() {
        let wrong = EmploymentChange {
            status: Some(WorkerStatus::Active),
            ..Default::default()
        };
        assert_eq!(
            failing(&action(ActionType::LeaveStart, wrong.clone())),
            ["change.status"]
        );
        assert_eq!(
            failing(&action(
                ActionType::LeaveReturn,
                EmploymentChange {
                    status: Some(WorkerStatus::Inactive),
                    ..Default::default()
                }
            )),
            ["change.status"]
        );
        assert!(failing(&action(ActionType::LeaveStart, EmploymentChange::default())).is_empty());
        assert!(
            failing(&action(
                ActionType::LeaveReturn,
                EmploymentChange::default()
            ))
            .is_empty()
        );

        let start = normalize_change(ActionType::LeaveStart, EmploymentChange::default());
        assert_eq!(start.status, Some(WorkerStatus::Inactive));
        let back = normalize_change(ActionType::LeaveReturn, EmploymentChange::default());
        assert_eq!(back.status, Some(WorkerStatus::Active));
    }

    #[test]
    fn hire_needs_active_status_and_start_date() {
        assert_eq!(
            failing(&action(ActionType::Hire, EmploymentChange::default())),
            ["change.status", "change.start_date"]
        );
        let ok = EmploymentChange {
            status: Some(WorkerStatus::Active),
            start_date: Some(Some(day("2026-03-01"))),
            ..Default::default()
        };
        assert!(failing(&action(ActionType::Hire, ok.clone())).is_empty());
        assert!(failing(&action(ActionType::Rehire, ok)).is_empty());
    }

    #[test]
    fn other_types_have_no_extra_rules() {
        for t in [
            ActionType::PayChange,
            ActionType::RoleChange,
            ActionType::Promotion,
            ActionType::ProfileChange,
        ] {
            assert!(failing(&action(t, EmploymentChange::default())).is_empty());
        }
    }

    #[test]
    fn reason_and_notes_limits() {
        let mut a = action(ActionType::PayChange, EmploymentChange::default());
        a.reason_code = " ".into();
        assert_eq!(failing(&a), ["reason_code"]);
        a.reason_code = "x".repeat(51);
        assert_eq!(failing(&a), ["reason_code"]);
        a.reason_code = "merit".into();
        a.notes = Some("n".repeat(4001));
        assert_eq!(failing(&a), ["notes"]);
    }

    #[test]
    fn rejection_requires_a_note() {
        let none = DecisionInput::default();
        assert!(validate_decision(&none, false).is_ok());
        assert!(validate_decision(&none, true).is_err());
        let blank = DecisionInput {
            decision_note: Some("  ".into()),
        };
        assert!(validate_decision(&blank, true).is_err());
        let ok = DecisionInput {
            decision_note: Some("budget".into()),
        };
        assert!(validate_decision(&ok, true).is_ok());
    }

    #[test]
    fn due_when_effective_on_or_before_today() {
        assert!(is_due(day("2026-03-01"), day("2026-03-01")));
        assert!(is_due(day("2026-02-28"), day("2026-03-01")));
        assert!(!is_due(day("2026-03-02"), day("2026-03-01")));
    }
}
