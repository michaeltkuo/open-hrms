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
    /// Read compensation agreements (pay terms).
    AgreementsRead,
    /// Create agreement versions.
    AgreementsWrite,
    /// Read offers and templates.
    OffersRead,
    /// Draft, send and void offers.
    OffersWrite,
    /// Create and edit document templates.
    TemplatesManage,
    /// Read onboarding checklists.
    OnboardingRead,
    /// Generate checklists, complete employer tasks, waive tasks.
    OnboardingManage,
    /// Read non-confidential documents.
    DocumentsRead,
    /// Upload and archive documents.
    DocumentsWrite,
    /// Read and write confidential files (I-9, identity, medical). Humans only.
    ConfidentialAccess,
    /// Create, publish and track policies.
    PoliciesManage,
    /// Run bulk imports.
    ImportsRun,
    /// Read events, shifts and the schedule.
    SchedulesRead,
    /// Create events and shifts; assign and approve shift requests and swaps.
    SchedulesWrite,
    /// Read time entries, timesheets and work logs.
    TimeRead,
    /// Edit others' time entries; approve timesheets and work logs.
    TimeManage,
    /// Configure time-off types, policies and holidays; adjust balances.
    TimeOffConfigure,
    /// Approve or deny time-off requests.
    TimeOffApprove,
    /// Read pay schedules, pay runs, contractor payments and year-end data.
    PayRead,
    /// Build, change and lock pay runs; record contractor payments; exports.
    PayManage,
    /// Manage webhook subscriptions. Humans only.
    WebhooksManage,
    /// Read feedback, 1:1s, goals and corrective actions.
    FeedbackRead,
    /// Write feedback, 1:1s, goals and corrective actions.
    FeedbackWrite,
    /// Open and work HR cases. Humans only.
    CasesAccess,
    /// Read training and certifications.
    TrainingRead,
    /// Manage training items, assignments and certifications.
    TrainingManage,
    /// Run offboarding checklists.
    OffboardingManage,
    /// Run reports and exports.
    ReportsRead,
}

impl Permission {
    /// The snake_case name used in API and audit output (matches the serde name).
    pub fn as_str(self) -> &'static str {
        match self {
            Permission::OrgRead => "org_read",
            Permission::OrgWrite => "org_write",
            Permission::WorkersRead => "workers_read",
            Permission::WorkersWrite => "workers_write",
            Permission::SensitiveRead => "sensitive_read",
            Permission::SensitiveWrite => "sensitive_write",
            Permission::PersonnelActionsRead => "personnel_actions_read",
            Permission::PersonnelActionsWrite => "personnel_actions_write",
            Permission::PersonnelActionsApprove => "personnel_actions_approve",
            Permission::AuditRead => "audit_read",
            Permission::UsersManage => "users_manage",
            Permission::AgreementsRead => "agreements_read",
            Permission::AgreementsWrite => "agreements_write",
            Permission::OffersRead => "offers_read",
            Permission::OffersWrite => "offers_write",
            Permission::TemplatesManage => "templates_manage",
            Permission::OnboardingRead => "onboarding_read",
            Permission::OnboardingManage => "onboarding_manage",
            Permission::DocumentsRead => "documents_read",
            Permission::DocumentsWrite => "documents_write",
            Permission::ConfidentialAccess => "confidential_access",
            Permission::PoliciesManage => "policies_manage",
            Permission::ImportsRun => "imports_run",
            Permission::SchedulesRead => "schedules_read",
            Permission::SchedulesWrite => "schedules_write",
            Permission::TimeRead => "time_read",
            Permission::TimeManage => "time_manage",
            Permission::TimeOffConfigure => "time_off_configure",
            Permission::TimeOffApprove => "time_off_approve",
            Permission::PayRead => "pay_read",
            Permission::PayManage => "pay_manage",
            Permission::WebhooksManage => "webhooks_manage",
            Permission::FeedbackRead => "feedback_read",
            Permission::FeedbackWrite => "feedback_write",
            Permission::CasesAccess => "cases_access",
            Permission::TrainingRead => "training_read",
            Permission::TrainingManage => "training_manage",
            Permission::OffboardingManage => "offboarding_manage",
            Permission::ReportsRead => "reports_read",
        }
    }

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
            Permission::AgreementsRead => &[Owner, HrAdmin, PayrollAdmin, Accountant],
            Permission::AgreementsWrite => &[Owner, HrAdmin, PayrollAdmin],
            Permission::OffersRead => &[Owner, HrAdmin, PayrollAdmin],
            Permission::OffersWrite => &[Owner, HrAdmin],
            Permission::TemplatesManage => &[Owner, HrAdmin],
            Permission::OnboardingRead => &[Owner, HrAdmin, PayrollAdmin, Manager],
            Permission::OnboardingManage => &[Owner, HrAdmin],
            Permission::DocumentsRead => &[Owner, HrAdmin, PayrollAdmin],
            Permission::DocumentsWrite => &[Owner, HrAdmin, PayrollAdmin],
            Permission::ConfidentialAccess => &[Owner, HrAdmin],
            Permission::PoliciesManage => &[Owner, HrAdmin],
            Permission::ImportsRun => &[Owner, HrAdmin],
            Permission::SchedulesRead => &[Owner, HrAdmin, PayrollAdmin, Manager, Accountant],
            Permission::SchedulesWrite => &[Owner, HrAdmin, Manager],
            Permission::TimeRead => &[Owner, HrAdmin, PayrollAdmin, Manager, Accountant],
            Permission::TimeManage => &[Owner, HrAdmin, PayrollAdmin, Manager],
            Permission::TimeOffConfigure => &[Owner, HrAdmin],
            Permission::TimeOffApprove => &[Owner, HrAdmin, Manager],
            Permission::PayRead => &[Owner, HrAdmin, PayrollAdmin, Accountant],
            Permission::PayManage => &[Owner, PayrollAdmin],
            Permission::WebhooksManage => &[Owner],
            Permission::FeedbackRead => &[Owner, HrAdmin, Manager],
            Permission::FeedbackWrite => &[Owner, HrAdmin, Manager],
            Permission::CasesAccess => &[Owner, HrAdmin, Investigator],
            Permission::TrainingRead => &[Owner, HrAdmin, Manager],
            Permission::TrainingManage => &[Owner, HrAdmin],
            Permission::OffboardingManage => &[Owner, HrAdmin],
            Permission::ReportsRead => &[Owner, HrAdmin, PayrollAdmin, Accountant],
        }
    }

    /// Permissions an AI agent token may never use, whatever its user's roles.
    pub fn human_only(self) -> bool {
        matches!(
            self,
            Permission::SensitiveRead
                | Permission::SensitiveWrite
                | Permission::UsersManage
                | Permission::ConfidentialAccess
                | Permission::WebhooksManage
                | Permission::CasesAccess
        )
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
    /// Whether the actor holds `p`. Agent actors never hold human-only permissions.
    pub fn has(&self, p: Permission) -> bool {
        if self.actor_type == ActorType::Agent && p.human_only() {
            return false;
        }
        p.granted_to().iter().any(|r| self.roles.contains(r))
    }

    pub fn require(&self, p: Permission) -> Result<(), Error> {
        if self.actor_type == ActorType::Agent && p.human_only() {
            return Err(Error::Forbidden(format!(
                "{} is not available to agent tokens",
                p.as_str()
            )));
        }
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

    /// True for a person signed in with a `user` token (not an agent or the system).
    pub fn is_human(&self) -> bool {
        self.actor_type == ActorType::User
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

    fn agent(roles: &[AccessRole]) -> Actor {
        Actor {
            actor_type: ActorType::Agent,
            ..actor(roles)
        }
    }

    fn user(roles: &[AccessRole]) -> Actor {
        Actor {
            actor_type: ActorType::User,
            ..actor(roles)
        }
    }

    #[test]
    fn agent_owner_is_refused_human_only_permissions() {
        let a = agent(&[AccessRole::Owner]);
        assert!(a.require(Permission::SensitiveRead).is_err());
        assert!(a.require(Permission::UsersManage).is_err());
        assert!(a.require(Permission::SensitiveWrite).is_err());
        assert!(a.require(Permission::WorkersRead).is_ok());
        assert!(!a.has(Permission::SensitiveRead));
        assert!(a.has(Permission::WorkersRead));
    }

    #[test]
    fn user_owner_holds_human_only_permissions() {
        let u = user(&[AccessRole::Owner]);
        assert!(u.require(Permission::SensitiveRead).is_ok());
        assert!(u.require(Permission::UsersManage).is_ok());
        assert!(u.require(Permission::WorkersRead).is_ok());
        assert!(u.is_human());
        assert!(!agent(&[]).is_human());
    }

    #[test]
    fn human_only_set_is_exact() {
        let all = [
            Permission::OrgRead,
            Permission::OrgWrite,
            Permission::WorkersRead,
            Permission::WorkersWrite,
            Permission::SensitiveRead,
            Permission::SensitiveWrite,
            Permission::PersonnelActionsRead,
            Permission::PersonnelActionsWrite,
            Permission::PersonnelActionsApprove,
            Permission::AuditRead,
            Permission::UsersManage,
        ];
        let human: Vec<_> = all.iter().filter(|p| p.human_only()).collect();
        assert_eq!(
            human,
            [
                &Permission::SensitiveRead,
                &Permission::SensitiveWrite,
                &Permission::UsersManage
            ]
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
