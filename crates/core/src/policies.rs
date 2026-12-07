//! Policies and acknowledgements (PRD §6.14, v0.2 WP-212).
//!
//! A policy has a draft body that HR edits freely. Publishing copies its title and body into an
//! immutable version. Workers acknowledge a version; a newly published version must be acknowledged
//! again. A policy either takes a plain acknowledgement (a ticked box) or an e-signature.
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::Result;
use crate::validate::Validator;
use crate::workers::{WorkerStatus, WorkerType};

/// Longest allowed policy title, in characters.
pub const TITLE_MAX: usize = 200;
/// Longest allowed policy body, in characters.
pub const BODY_MAX: usize = 100_000;

/// Lifecycle of a policy. Drafts are editable; `Published` has at least one version;
/// `Archived` policies are no longer shown to workers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PolicyStatus {
    Draft,
    Published,
    Archived,
}

impl PolicyStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            PolicyStatus::Draft => "draft",
            PolicyStatus::Published => "published",
            PolicyStatus::Archived => "archived",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "draft" => PolicyStatus::Draft,
            "published" => PolicyStatus::Published,
            "archived" => PolicyStatus::Archived,
            _ => return None,
        })
    }
}

/// Input for creating a policy (always starts as a draft at version 0).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewPolicy {
    pub title: String,
    pub body: String,
    pub worker_types: Vec<WorkerType>,
    #[serde(default)]
    pub required_at_onboarding: bool,
    #[serde(default)]
    pub requires_signature: bool,
}

/// Input for editing a policy's draft fields. Absent fields are left as they are.
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct UpdatePolicy {
    pub title: Option<String>,
    pub body: Option<String>,
    pub worker_types: Option<Vec<WorkerType>>,
    pub required_at_onboarding: Option<bool>,
    pub requires_signature: Option<bool>,
}

/// A stored policy. `title` and `body` are the draft; the published text lives in `policy_versions`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Policy {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub title: String,
    pub body: String,
    /// 0 until the first publish, then incremented by each publish.
    pub version: i32,
    pub status: PolicyStatus,
    /// Which worker types the policy applies to. Never empty.
    pub worker_types: Vec<WorkerType>,
    /// WP-211 adds an acknowledgement task for this policy to new onboarding checklists.
    pub required_at_onboarding: bool,
    /// The acknowledgement records an e-signature (typed legal name) instead of a ticked box.
    pub requires_signature: bool,
    pub published_at: Option<DateTime<Utc>>,
    pub created_by: Uuid,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// What a worker sends to acknowledge the current version of a policy.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AcknowledgeInput {
    /// The version the worker read. Must equal the policy's current version.
    pub version: i32,
    /// Required when the policy requires a signature: the worker's typed legal name.
    pub typed_name: Option<String>,
    /// The worker ticked the box. Must be `true`.
    #[serde(default)]
    pub consent: bool,
}

/// A policy as a worker sees it: the current published version, rendered for display.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MyPolicy {
    pub policy_id: Uuid,
    pub title: String,
    pub version: i32,
    /// The version body rendered to an HTML fragment (merge fields left empty).
    pub html: String,
    pub requires_signature: bool,
    pub acknowledged_at: Option<DateTime<Utc>>,
}

/// One applicable worker's acknowledgement of the current version of a policy.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AcknowledgementStatus {
    pub worker_id: Uuid,
    /// "First Last" from the worker's legal name.
    pub name: String,
    /// `None` when the worker has not acknowledged the current version.
    pub acknowledged_at: Option<DateTime<Utc>>,
}

/// A stored acknowledgement of one policy version by one worker. Immutable.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PolicyAcknowledgement {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub policy_id: Uuid,
    pub policy_version: i32,
    pub worker_id: Uuid,
    pub user_id: Uuid,
    /// Set when the policy required a signature.
    pub signature_id: Option<Uuid>,
    pub acknowledged_at: DateTime<Utc>,
}

/// Whether a policy with these worker types applies to a worker of this type and status. Candidates,
/// active and inactive workers are covered; terminated workers are not.
pub fn policy_applies(
    policy_types: &[WorkerType],
    worker_type: WorkerType,
    status: WorkerStatus,
) -> bool {
    policy_types.contains(&worker_type)
        && matches!(
            status,
            WorkerStatus::Candidate | WorkerStatus::Active | WorkerStatus::Inactive
        )
}

/// Removes repeated worker types, keeping the first occurrence of each.
pub fn normalize_worker_types(types: &[WorkerType]) -> Vec<WorkerType> {
    let mut out: Vec<WorkerType> = Vec::with_capacity(types.len());
    for t in types {
        if !out.contains(t) {
            out.push(*t);
        }
    }
    out
}

fn validate_worker_types(v: &mut Validator, types: &[WorkerType]) {
    v.check(
        !types.is_empty(),
        "worker_types",
        "must include at least one of employee, contractor",
    );
}

/// Title 1..=200 characters, body 1..=100,000 characters, at least one worker type.
pub fn validate_new_policy(input: &NewPolicy) -> Result<()> {
    let mut v = Validator::new();
    v.required("title", &input.title, TITLE_MAX);
    v.required("body", &input.body, BODY_MAX);
    validate_worker_types(&mut v, &input.worker_types);
    v.finish()
}

/// Checks only the fields that are present.
pub fn validate_update_policy(input: &UpdatePolicy) -> Result<()> {
    let mut v = Validator::new();
    if let Some(title) = &input.title {
        v.required("title", title, TITLE_MAX);
    }
    if let Some(body) = &input.body {
        v.required("body", body, BODY_MAX);
    }
    if let Some(types) = &input.worker_types {
        validate_worker_types(&mut v, types);
    }
    v.finish()
}

/// A plain acknowledgement (no signature) needs the box ticked.
pub fn validate_plain_acknowledgement(input: &AcknowledgeInput) -> Result<()> {
    let mut v = Validator::new();
    v.check(input.consent, "consent", "must be accepted");
    v.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Error;
    use serde_json::json;

    fn new_policy(title: &str, body: &str, types: Vec<WorkerType>) -> NewPolicy {
        NewPolicy {
            title: title.into(),
            body: body.into(),
            worker_types: types,
            required_at_onboarding: false,
            requires_signature: false,
        }
    }

    fn fields(r: Result<()>) -> Vec<String> {
        let Err(Error::Validation(errs)) = r else {
            panic!("expected validation error")
        };
        errs.into_iter().map(|e| e.field).collect()
    }

    #[test]
    fn new_policy_rules() {
        use WorkerType::*;
        assert!(validate_new_policy(&new_policy("Remote work", "Text", vec![Employee])).is_ok());
        assert_eq!(
            fields(validate_new_policy(&new_policy(" ", "", vec![]))),
            ["title", "body", "worker_types"]
        );
        let long_title = "t".repeat(TITLE_MAX + 1);
        assert_eq!(
            fields(validate_new_policy(&new_policy(
                &long_title,
                "x",
                vec![Contractor]
            ))),
            ["title"]
        );
        let long_body = "b".repeat(BODY_MAX + 1);
        assert_eq!(
            fields(validate_new_policy(&new_policy(
                "T",
                &long_body,
                vec![Contractor]
            ))),
            ["body"]
        );
    }

    #[test]
    fn update_checks_only_present_fields() {
        assert!(validate_update_policy(&UpdatePolicy::default()).is_ok());
        let blank_title = UpdatePolicy {
            title: Some("  ".into()),
            ..Default::default()
        };
        assert_eq!(fields(validate_update_policy(&blank_title)), ["title"]);
        let no_types = UpdatePolicy {
            worker_types: Some(vec![]),
            ..Default::default()
        };
        assert_eq!(fields(validate_update_policy(&no_types)), ["worker_types"]);
    }

    #[test]
    fn applicability_by_type_and_status() {
        use WorkerStatus as S;
        use WorkerType::*;
        let cases = [
            (vec![Employee], Employee, S::Active, true),
            (vec![Employee], Contractor, S::Active, false),
            (vec![Employee, Contractor], Contractor, S::Candidate, true),
            (vec![Employee, Contractor], Employee, S::Inactive, true),
            (vec![Employee, Contractor], Employee, S::Terminated, false),
        ];
        for (types, worker_type, status, want) in cases {
            assert_eq!(
                policy_applies(&types, worker_type, status),
                want,
                "{types:?} {worker_type:?} {status:?}"
            );
        }
    }

    #[test]
    fn worker_types_are_deduplicated_in_order() {
        use WorkerType::*;
        assert_eq!(
            normalize_worker_types(&[Contractor, Employee, Contractor]),
            [Contractor, Employee]
        );
    }

    #[test]
    fn plain_acknowledgement_needs_consent() {
        let mut input = AcknowledgeInput {
            version: 1,
            typed_name: None,
            consent: false,
        };
        assert_eq!(fields(validate_plain_acknowledgement(&input)), ["consent"]);
        input.consent = true;
        assert!(validate_plain_acknowledgement(&input).is_ok());
    }

    #[test]
    fn inputs_reject_unknown_fields() {
        assert!(
            serde_json::from_value::<NewPolicy>(json!({
                "title": "T", "body": "B", "worker_types": ["employee"], "salary": 1
            }))
            .is_err()
        );
        assert!(serde_json::from_value::<UpdatePolicy>(json!({"salary": 1})).is_err());
        assert!(
            serde_json::from_value::<AcknowledgeInput>(json!({"version": 1, "salary": 1})).is_err()
        );
        assert!(
            serde_json::from_value::<NewPolicy>(json!({
                "title": "T", "body": "B", "worker_types": ["vendor"]
            }))
            .is_err()
        );
    }

    #[test]
    fn status_round_trips() {
        for s in [
            PolicyStatus::Draft,
            PolicyStatus::Published,
            PolicyStatus::Archived,
        ] {
            assert_eq!(PolicyStatus::parse(s.as_str()), Some(s));
        }
        assert_eq!(PolicyStatus::parse("retired"), None);
    }
}
