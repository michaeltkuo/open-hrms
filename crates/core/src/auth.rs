//! Who is acting, and what they may do.
//!
//! v0.1 uses a fixed role → permission table. Scoping by location/department
//! (PRD PLT-2) is added later without changing call sites: handlers call
//! `actor.require(Permission::X)?` and nothing else.
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::Error;

/// Built-in access roles (PRD PLT-1). Not to be confused with job roles (`roles` module).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccessRole {
    Owner,
    HrAdmin,
    PayrollAdmin,
    Manager,
    Employee,
    Contractor,
    Accountant,
    Investigator,
}

impl AccessRole {
    pub fn as_str(self) -> &'static str {
        match self {
            AccessRole::Owner => "owner",
            AccessRole::HrAdmin => "hr_admin",
            AccessRole::PayrollAdmin => "payroll_admin",
            AccessRole::Manager => "manager",
            AccessRole::Employee => "employee",
            AccessRole::Contractor => "contractor",
            AccessRole::Accountant => "accountant",
            AccessRole::Investigator => "investigator",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "owner" => AccessRole::Owner,
            "hr_admin" => AccessRole::HrAdmin,
            "payroll_admin" => AccessRole::PayrollAdmin,
            "manager" => AccessRole::Manager,
            "employee" => AccessRole::Employee,
            "contractor" => AccessRole::Contractor,
            "accountant" => AccessRole::Accountant,
            "investigator" => AccessRole::Investigator,
            _ => return None,
        })
    }
}

/// Fine-grained permissions. Add new ones at the end of the list and to `granted_to`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Permission {
    /// Read organization setup: legal employers, locations, departments, job roles, custom field definitions.
    OrgRead,
    /// Change organization setup.
    OrgWrite,
    /// Read basic worker records (no sensitive data).
    WorkersRead,
    /// Create and change worker records.
    WorkersWrite,
    /// Read decrypted sensitive data (SSN/TIN, DOB, bank). Every read is audited.
    SensitiveRead,
    /// Write sensitive data.
    SensitiveWrite,
    /// Read personnel actions (employment history).
    PersonnelActionsRead,
    /// Request personnel actions.
    PersonnelActionsWrite,
    /// Approve or reject personnel actions.
    PersonnelActionsApprove,
    /// Read the audit log.
    AuditRead,
    /// Manage users and API tokens.
    UsersManage,
}

impl Permission {
    /// The access roles that hold this permission.
    pub fn granted_to(self) -> &'static [AccessRole] {
        use AccessRole::*;
        match self {
            Permission::OrgRead => &[
                Owner,
                HrAdmin,
                PayrollAdmin,
                Manager,
                Accountant,
                Employee,
                Contractor,
            ],
            Permission::OrgWrite => &[Owner, HrAdmin],
            Permission::WorkersRead => &[Owner, HrAdmin, PayrollAdmin, Manager, Accountant],
            Permission::WorkersWrite => &[Owner, HrAdmin],
            Permission::SensitiveRead => &[Owner, HrAdmin, PayrollAdmin],
            Permission::SensitiveWrite => &[Owner, HrAdmin, PayrollAdmin],
            Permission::PersonnelActionsRead => &[Owner, HrAdmin, PayrollAdmin, Manager],
            Permission::PersonnelActionsWrite => &[Owner, HrAdmin, Manager],
            Permission::PersonnelActionsApprove => &[Owner, HrAdmin],
            Permission::AuditRead => &[Owner, HrAdmin],
            Permission::UsersManage => &[Owner],
        }
    }
}

/// Whether a request comes from a person, an AI agent (MCP) or the system itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActorType {
    User,
    Agent,
    System,
}

impl ActorType {
    pub fn as_str(self) -> &'static str {
        match self {
            ActorType::User => "user",
            ActorType::Agent => "agent",
            ActorType::System => "system",
        }
    }
}

/// The authenticated caller of every operation.
#[derive(Debug, Clone, Serialize)]
pub struct Actor {
    pub user_id: Uuid,
    pub organization_id: Uuid,
    pub actor_type: ActorType,
    pub roles: Vec<AccessRole>,
    /// The worker record linked to this user, if any (for self-service).
    pub worker_id: Option<Uuid>,
}

impl Actor {
    pub fn has(&self, p: Permission) -> bool {
        p.granted_to().iter().any(|r| self.roles.contains(r))
    }

    pub fn require(&self, p: Permission) -> Result<(), Error> {
        if self.has(p) {
            Ok(())
        } else {
            Err(Error::Forbidden(format!("{p:?}")))
        }
    }

    /// True when the actor is the worker identified by `worker_id` (self-service).
    pub fn is_self(&self, worker_id: Uuid) -> bool {
        self.worker_id == Some(worker_id)
    }

    /// An all-powerful actor for setup commands and tests.
    pub fn system(organization_id: Uuid) -> Self {
        Actor {
            user_id: Uuid::nil(),
            organization_id,
            actor_type: ActorType::System,
            roles: vec![AccessRole::Owner],
            worker_id: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn actor(roles: &[AccessRole]) -> Actor {
        Actor {
            roles: roles.to_vec(),
            ..Actor::system(Uuid::nil())
        }
    }

    #[test]
    fn manager_cannot_write_org() {
        assert!(
            actor(&[AccessRole::Manager])
                .require(Permission::OrgWrite)
                .is_err()
        );
        assert!(
            actor(&[AccessRole::HrAdmin])
                .require(Permission::OrgWrite)
                .is_ok()
        );
    }

    #[test]
    fn roles_round_trip() {
        for r in [
            AccessRole::Owner,
            AccessRole::HrAdmin,
            AccessRole::Investigator,
        ] {
            assert_eq!(AccessRole::parse(r.as_str()), Some(r));
        }
    }
}
