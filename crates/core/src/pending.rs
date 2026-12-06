//! Pending agent actions (PLT-8, WP-208). An operation an agent asked for waits here until a person
//! approves or rejects it. See `docs/engineering/v0.2-design.md` ("Pending agent actions").
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::Result;
use crate::validate::Validator;

/// Lifecycle of a pending action. Stored as TEXT with a CHECK constraint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PendingStatus {
    /// Waiting for a person.
    Pending,
    /// A person approved it and the executor succeeded.
    Approved,
    /// A person rejected it.
    Rejected,
    /// A person approved it but the executor failed.
    Failed,
}

impl PendingStatus {
    /// The snake_case name stored in the database.
    pub fn as_str(self) -> &'static str {
        match self {
            PendingStatus::Pending => "pending",
            PendingStatus::Approved => "approved",
            PendingStatus::Rejected => "rejected",
            PendingStatus::Failed => "failed",
        }
    }

    /// Parses the database name. Unknown names give `None`.
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "pending" => PendingStatus::Pending,
            "approved" => PendingStatus::Approved,
            "rejected" => PendingStatus::Rejected,
            "failed" => PendingStatus::Failed,
            _ => return None,
        })
    }
}

/// An operation an agent requested and a person has yet to decide.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PendingAction {
    pub id: Uuid,
    pub organization_id: Uuid,
    /// Executor key, e.g. `personnel_action.approve`.
    pub kind: String,
    /// One line for the person deciding, e.g. "Approve role_change for Ada Lovelace effective 2099-01-01".
    pub summary: String,
    /// Input for the executor. Interpreted only by the executor registered for `kind`.
    pub payload: Value,
    pub status: PendingStatus,
    /// The actor (usually an agent) that asked for the operation.
    pub requested_by: Uuid,
    /// The person who approved, rejected or failed the action.
    pub decided_by: Option<Uuid>,
    pub decided_at: Option<DateTime<Utc>>,
    /// The reason a person gave when rejecting.
    pub decision_note: Option<String>,
    /// What the executor returned on approval, or `{"error": ...}` when it failed.
    pub result: Option<Value>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Checks the fields an agent supplies when it queues an action.
pub fn validate_new_pending(kind: &str, summary: &str) -> Result<()> {
    let mut v = Validator::new();
    v.required("kind", kind, 100);
    v.required("summary", summary, 500);
    v.finish()
}

/// A rejection needs a reason, so the requester can see why.
pub fn validate_rejection_note(note: &str) -> Result<()> {
    let mut v = Validator::new();
    v.required("note", note, 4000);
    v.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Error;

    #[test]
    fn status_round_trips_through_its_database_name() {
        for s in [
            PendingStatus::Pending,
            PendingStatus::Approved,
            PendingStatus::Rejected,
            PendingStatus::Failed,
        ] {
            assert_eq!(PendingStatus::parse(s.as_str()), Some(s));
        }
        assert_eq!(PendingStatus::parse("cancelled"), None);
    }

    #[test]
    fn status_serializes_snake_case() {
        assert_eq!(
            serde_json::to_string(&PendingStatus::Rejected).unwrap(),
            "\"rejected\""
        );
        let s: PendingStatus = serde_json::from_str("\"failed\"").unwrap();
        assert_eq!(s, PendingStatus::Failed);
    }

    #[test]
    fn new_action_needs_kind_and_summary() {
        assert!(validate_new_pending("personnel_action.approve", "Approve hire").is_ok());
        let Err(Error::Validation(errs)) = validate_new_pending(" ", "") else {
            panic!("blank kind and summary must fail")
        };
        let fields: Vec<_> = errs.iter().map(|e| e.field.as_str()).collect();
        assert_eq!(fields, ["kind", "summary"]);
    }

    #[test]
    fn rejection_needs_a_note() {
        assert!(validate_rejection_note("duplicate of 42").is_ok());
        let Err(Error::Validation(errs)) = validate_rejection_note("   ") else {
            panic!("blank note must fail")
        };
        assert_eq!(errs[0].field, "note");
    }
}
