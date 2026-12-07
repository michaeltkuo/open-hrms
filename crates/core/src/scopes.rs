//! Scoped permissions for managers (PRD PLT-2).
//!
//! A user is *scoped* when they hold the `Manager` role and none of the roles that see
//! the whole organization (`Owner`, `HrAdmin`, `PayrollAdmin`, `Accountant`). A scoped
//! user's org-wide permissions apply only to the workers in their scope: the workers who
//! report to them (directly or indirectly) plus the workers matched by their `user_scopes`
//! rows. The store computes that set; this module holds the pure rules.
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::Error;
use crate::auth::AccessRole;

/// What a `user_scopes` row matches on. Stored as `TEXT`, snake_case.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScopeKind {
    /// Workers whose `department_id` is `ref_id`.
    Department,
    /// Workers whose `home_location_id` is `ref_id`.
    WorkLocation,
    /// Workers whose `legal_employer_id` is `ref_id`.
    LegalEmployer,
}

impl ScopeKind {
    /// The snake_case name stored in the database and used in the API.
    pub fn as_str(self) -> &'static str {
        match self {
            ScopeKind::Department => "department",
            ScopeKind::WorkLocation => "work_location",
            ScopeKind::LegalEmployer => "legal_employer",
        }
    }

    /// Parses the stored name. Unknown names return `None`.
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "department" => ScopeKind::Department,
            "work_location" => ScopeKind::WorkLocation,
            "legal_employer" => ScopeKind::LegalEmployer,
            _ => return None,
        })
    }
}

/// One `user_scopes` row: extra workers a scoped user may act on.
#[derive(Debug, Clone, Serialize)]
pub struct UserScope {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub user_id: Uuid,
    pub kind: ScopeKind,
    pub ref_id: Uuid,
    pub created_at: DateTime<Utc>,
}

/// Body of `POST /users/{id}/scopes`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewUserScope {
    pub kind: ScopeKind,
    pub ref_id: Uuid,
}

/// True when the roles make a user subject to scope: `Manager` and none of the
/// organization-wide roles.
pub fn is_scoped(roles: &[AccessRole]) -> bool {
    roles.contains(&AccessRole::Manager)
        && !roles.iter().any(|r| {
            matches!(
                r,
                AccessRole::Owner
                    | AccessRole::HrAdmin
                    | AccessRole::PayrollAdmin
                    | AccessRole::Accountant
            )
        })
}

/// The error for a worker outside the actor's scope.
pub fn outside_scope() -> Error {
    Error::Forbidden("worker is outside your scope".into())
}

/// Maximum number of reporting levels followed when computing the manager chain.
pub const MAX_CHAIN_DEPTH: i64 = 20;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manager_alone_is_scoped() {
        assert!(is_scoped(&[AccessRole::Manager]));
        assert!(is_scoped(&[AccessRole::Manager, AccessRole::Employee]));
        assert!(is_scoped(&[AccessRole::Manager, AccessRole::Investigator]));
    }

    #[test]
    fn org_wide_roles_lift_scope() {
        let lifting = [
            AccessRole::Owner,
            AccessRole::HrAdmin,
            AccessRole::PayrollAdmin,
            AccessRole::Accountant,
        ];
        for role in lifting {
            assert!(
                !is_scoped(&[AccessRole::Manager, role]),
                "{role:?} should lift scope"
            );
        }
    }

    #[test]
    fn non_managers_are_never_scoped() {
        let cases: &[&[AccessRole]] = &[
            &[],
            &[AccessRole::Employee],
            &[AccessRole::Contractor],
            &[AccessRole::Accountant],
            &[AccessRole::Investigator, AccessRole::Employee],
            &[AccessRole::HrAdmin],
        ];
        for roles in cases {
            assert!(!is_scoped(roles), "{roles:?} should not be scoped");
        }
    }

    #[test]
    fn scope_kind_round_trips() {
        for k in [
            ScopeKind::Department,
            ScopeKind::WorkLocation,
            ScopeKind::LegalEmployer,
        ] {
            assert_eq!(ScopeKind::parse(k.as_str()), Some(k));
        }
        assert_eq!(ScopeKind::parse("team"), None);
        assert_eq!(ScopeKind::WorkLocation.as_str(), "work_location");
    }

    #[test]
    fn scope_kind_serde_matches_as_str() {
        let json = serde_json::to_string(&ScopeKind::LegalEmployer).unwrap();
        assert_eq!(json, "\"legal_employer\"");
    }
}
