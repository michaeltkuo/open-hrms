//! Policies and acknowledgements (v0.2 WP-212). Drafts are edited in `policies`; publishing writes an
//! immutable row to `policy_versions`. Workers see and acknowledge only published versions.
use std::collections::HashMap;

use chrono::{DateTime, Utc};
use hrms_core::auth::{Actor, Permission};
use hrms_core::ids::new_id;
use hrms_core::notifications::NewNotification;
use hrms_core::policies::*;
use hrms_core::signatures::SignInput;
use hrms_core::templates::render_html;
use hrms_core::workers::{WorkerStatus, WorkerType};
use hrms_core::{Error, Result};
use serde_json::json;
use uuid::Uuid;

use crate::Store;
use crate::audit;
use crate::db::{Tx, db_err, now};
use crate::notifications::notify;
use crate::signatures::{SignatureRecord, record_signature_in_tx};

const POLICY: &str = "policy";
const ACKNOWLEDGEMENT: &str = "policy_acknowledgement";
const ONBOARDING_TASK: &str = "onboarding_task";

const POLICY_COLS: &str = "id, organization_id, title, body, version, status, worker_types, required_at_onboarding, requires_signature, published_at, created_by, created_at, updated_at";

type Conn = sqlx::sqlite::SqliteConnection;

#[derive(sqlx::FromRow)]
struct PolicyRow {
    id: Uuid,
    organization_id: Uuid,
    title: String,
    body: String,
    version: i32,
    status: String,
    worker_types: String,
    required_at_onboarding: bool,
    requires_signature: bool,
    published_at: Option<DateTime<Utc>>,
    created_by: Uuid,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

fn policy_from_row(r: PolicyRow) -> Result<Policy> {
    Ok(Policy {
        id: r.id,
        organization_id: r.organization_id,
        title: r.title,
        body: r.body,
        version: r.version,
        status: PolicyStatus::parse(&r.status)
            .ok_or_else(|| Error::internal("unknown policy status"))?,
        worker_types: serde_json::from_str(&r.worker_types).map_err(Error::internal)?,
        required_at_onboarding: r.required_at_onboarding,
        requires_signature: r.requires_signature,
        published_at: r.published_at,
        created_by: r.created_by,
        created_at: r.created_at,
        updated_at: r.updated_at,
    })
}

/// Reads one policy in the organization. Other organizations get `NotFound`.
async fn load_policy(conn: &mut Conn, org: Uuid, id: Uuid) -> Result<Policy> {
    let row = sqlx::query_as::<_, PolicyRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {POLICY_COLS} FROM policies WHERE organization_id = ? AND id = ?"
    )))
    .bind(org)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)?;
    policy_from_row(row.ok_or(Error::NotFound(POLICY))?)
}

async fn insert_policy(tx: &mut Tx, p: &Policy) -> Result<()> {
    let types = serde_json::to_string(&p.worker_types).map_err(Error::internal)?;
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "INSERT INTO policies ({POLICY_COLS}) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"
    )))
    .bind(p.id)
    .bind(p.organization_id)
    .bind(&p.title)
    .bind(&p.body)
    .bind(p.version)
    .bind(p.status.as_str())
    .bind(types)
    .bind(p.required_at_onboarding)
    .bind(p.requires_signature)
    .bind(p.published_at)
    .bind(p.created_by)
    .bind(p.created_at)
    .bind(p.updated_at)
    .execute(&mut **tx)
    .await
    .map_err(db_err)?;
    Ok(())
}

/// A worker as needed for applicability and naming.
struct WorkerRef {
    id: Uuid,
    /// "First Last" from the legal name.
    name: String,
    email: Option<String>,
    worker_type: WorkerType,
    status: WorkerStatus,
}

#[derive(sqlx::FromRow)]
struct WorkerRow {
    id: Uuid,
    legal_first_name: String,
    legal_last_name: String,
    email: Option<String>,
    worker_type: String,
    status: String,
}

fn worker_from_row(r: WorkerRow) -> Result<WorkerRef> {
    Ok(WorkerRef {
        id: r.id,
        name: format!("{} {}", r.legal_first_name, r.legal_last_name),
        email: r.email,
        worker_type: WorkerType::parse(&r.worker_type)
            .ok_or_else(|| Error::internal("unknown worker type"))?,
        status: WorkerStatus::parse(&r.status)
            .ok_or_else(|| Error::internal("unknown worker status"))?,
    })
}

async fn load_worker(conn: &mut Conn, org: Uuid, id: Uuid) -> Result<Option<WorkerRef>> {
    let row = sqlx::query_as::<_, WorkerRow>(
        "SELECT id, legal_first_name, legal_last_name, email, worker_type, status
         FROM workers WHERE organization_id = ? AND id = ?",
    )
    .bind(org)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)?;
    row.map(worker_from_row).transpose()
}

/// Workers the policy applies to: right type, and candidate, active or inactive.
async fn applicable_workers(conn: &mut Conn, policy: &Policy) -> Result<Vec<WorkerRef>> {
    let rows = sqlx::query_as::<_, WorkerRow>(
        "SELECT id, legal_first_name, legal_last_name, email, worker_type, status
         FROM workers WHERE organization_id = ? AND status IN ('candidate', 'active', 'inactive')
         ORDER BY legal_last_name, legal_first_name",
    )
    .bind(policy.organization_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;
    let mut out = Vec::new();
    for r in rows {
        let w = worker_from_row(r)?;
        if policy_applies(&policy.worker_types, w.worker_type, w.status) {
            out.push(w);
        }
    }
    Ok(out)
}

/// Creates a draft policy at version 0.
pub async fn create_policy(store: &Store, actor: &Actor, input: NewPolicy) -> Result<Policy> {
    actor.require(Permission::PoliciesManage)?;
    validate_new_policy(&input)?;
    let t = now();
    let p = Policy {
        id: new_id(),
        organization_id: actor.organization_id,
        title: input.title.trim().to_string(),
        body: input.body,
        version: 0,
        status: PolicyStatus::Draft,
        worker_types: normalize_worker_types(&input.worker_types),
        required_at_onboarding: input.required_at_onboarding,
        requires_signature: input.requires_signature,
        published_at: None,
        created_by: actor.user_id,
        created_at: t,
        updated_at: t,
    };
    let mut tx = store.begin().await?;
    insert_policy(&mut tx, &p).await?;
    audit::record(
        &mut tx,
        actor,
        "create",
        POLICY,
        p.id,
        None::<&()>,
        Some(&p),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(p)
}

/// Edits the draft fields. Allowed in any status; workers still see the published version until the
/// next publish.
pub async fn update_policy(
    store: &Store,
    actor: &Actor,
    id: Uuid,
    input: UpdatePolicy,
) -> Result<Policy> {
    actor.require(Permission::PoliciesManage)?;
    validate_update_policy(&input)?;
    let mut tx = store.begin().await?;
    let before = load_policy(&mut tx, actor.organization_id, id).await?;
    let mut after = before.clone();
    if let Some(title) = input.title {
        after.title = title.trim().to_string();
    }
    if let Some(body) = input.body {
        after.body = body;
    }
    if let Some(types) = input.worker_types {
        after.worker_types = normalize_worker_types(&types);
    }
    if let Some(v) = input.required_at_onboarding {
        after.required_at_onboarding = v;
    }
    if let Some(v) = input.requires_signature {
        after.requires_signature = v;
    }
    after.updated_at = now();
    let types = serde_json::to_string(&after.worker_types).map_err(Error::internal)?;
    sqlx::query(
        "UPDATE policies SET title = ?, body = ?, worker_types = ?, required_at_onboarding = ?,
         requires_signature = ?, updated_at = ? WHERE organization_id = ? AND id = ?",
    )
    .bind(&after.title)
    .bind(&after.body)
    .bind(types)
    .bind(after.required_at_onboarding)
    .bind(after.requires_signature)
    .bind(after.updated_at)
    .bind(actor.organization_id)
    .bind(id)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    audit::record(
        &mut tx,
        actor,
        "update",
        POLICY,
        id,
        Some(&before),
        Some(&after),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(after)
}

/// Publishes the draft as the next version. Workers the policy applies to, with an active user,
/// get an in-app notification to acknowledge it.
pub async fn publish_policy(store: &Store, actor: &Actor, id: Uuid) -> Result<Policy> {
    actor.require(Permission::PoliciesManage)?;
    let mut tx = store.begin().await?;
    let before = load_policy(&mut tx, actor.organization_id, id).await?;
    if before.status == PolicyStatus::Archived {
        return Err(Error::Conflict("policy is archived".into()));
    }
    let t = now();
    let after = Policy {
        version: before.version + 1,
        status: PolicyStatus::Published,
        published_at: Some(t),
        updated_at: t,
        ..before.clone()
    };
    sqlx::query(
        "INSERT INTO policy_versions (policy_id, version, title, body, published_at)
         VALUES (?, ?, ?, ?, ?)",
    )
    .bind(id)
    .bind(after.version)
    .bind(&after.title)
    .bind(&after.body)
    .bind(t)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    sqlx::query(
        "UPDATE policies SET version = ?, status = 'published', published_at = ?, updated_at = ?
         WHERE organization_id = ? AND id = ?",
    )
    .bind(after.version)
    .bind(t)
    .bind(t)
    .bind(actor.organization_id)
    .bind(id)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    audit::record(
        &mut tx,
        actor,
        "publish",
        POLICY,
        id,
        Some(&before),
        Some(&after),
    )
    .await?;

    for w in applicable_workers(&mut tx, &after).await? {
        let users: Vec<Uuid> = sqlx::query_scalar(
            "SELECT id FROM users WHERE organization_id = ? AND worker_id = ? AND active = 1",
        )
        .bind(actor.organization_id)
        .bind(w.id)
        .fetch_all(&mut *tx)
        .await
        .map_err(db_err)?;
        for user_id in users {
            notify(
                &mut tx,
                NewNotification {
                    organization_id: actor.organization_id,
                    user_id: Some(user_id),
                    email_to: None,
                    kind: "policy".into(),
                    title: format!("Policy to acknowledge: {}", after.title),
                    body: format!(
                        "Version {} of \"{}\" is published. Please read it and acknowledge it.",
                        after.version, after.title
                    ),
                    link: Some("/me/policies".into()),
                },
            )
            .await?;
        }
    }
    tx.commit().await.map_err(db_err)?;
    Ok(after)
}

/// Stops showing the policy to workers. Archiving is final: an archived policy cannot be published.
pub async fn archive_policy(store: &Store, actor: &Actor, id: Uuid) -> Result<Policy> {
    actor.require(Permission::PoliciesManage)?;
    let mut tx = store.begin().await?;
    let before = load_policy(&mut tx, actor.organization_id, id).await?;
    if before.status == PolicyStatus::Archived {
        return Err(Error::Conflict("policy is already archived".into()));
    }
    let after = Policy {
        status: PolicyStatus::Archived,
        updated_at: now(),
        ..before.clone()
    };
    sqlx::query(
        "UPDATE policies SET status = 'archived', updated_at = ? WHERE organization_id = ? AND id = ?",
    )
    .bind(after.updated_at)
    .bind(actor.organization_id)
    .bind(id)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    audit::record(
        &mut tx,
        actor,
        "archive",
        POLICY,
        id,
        Some(&before),
        Some(&after),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(after)
}

pub async fn get_policy(store: &Store, actor: &Actor, id: Uuid) -> Result<Policy> {
    actor.require(Permission::PoliciesManage)?;
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    load_policy(&mut conn, actor.organization_id, id).await
}

pub async fn list_policies(store: &Store, actor: &Actor) -> Result<Vec<Policy>> {
    actor.require(Permission::PoliciesManage)?;
    let rows = sqlx::query_as::<_, PolicyRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {POLICY_COLS} FROM policies WHERE organization_id = ? ORDER BY title"
    )))
    .bind(actor.organization_id)
    .fetch_all(&store.pool)
    .await
    .map_err(db_err)?;
    rows.into_iter().map(policy_from_row).collect()
}

/// Every applicable worker and whether they have acknowledged the current version.
pub async fn acknowledgement_status(
    store: &Store,
    actor: &Actor,
    policy_id: Uuid,
) -> Result<Vec<AcknowledgementStatus>> {
    actor.require(Permission::PoliciesManage)?;
    let org = actor.organization_id;
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    let policy = load_policy(&mut conn, org, policy_id).await?;
    let workers = applicable_workers(&mut conn, &policy).await?;
    let acked: Vec<(Uuid, DateTime<Utc>)> = sqlx::query_as(
        "SELECT worker_id, acknowledged_at FROM policy_acknowledgements
         WHERE organization_id = ? AND policy_id = ? AND policy_version = ?",
    )
    .bind(org)
    .bind(policy_id)
    .bind(policy.version)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;
    let acked: HashMap<Uuid, DateTime<Utc>> = acked.into_iter().collect();
    Ok(workers
        .into_iter()
        .map(|w| AcknowledgementStatus {
            worker_id: w.id,
            name: w.name,
            acknowledged_at: acked.get(&w.id).copied(),
        })
        .collect())
}

#[derive(sqlx::FromRow)]
struct MyPolicyRow {
    policy_id: Uuid,
    worker_types: String,
    title: String,
    body: String,
    version: i32,
    requires_signature: bool,
    acknowledged_at: Option<DateTime<Utc>>,
}

/// The published policies that apply to the signed-in worker, at their current version. Humans
/// only; a user without a linked worker sees none.
pub async fn my_policies(store: &Store, actor: &Actor) -> Result<Vec<MyPolicy>> {
    if !actor.is_human() {
        return Err(Error::Forbidden(
            "only a person can read their policies".into(),
        ));
    }
    let Some(worker_id) = actor.worker_id else {
        return Ok(Vec::new());
    };
    let org = actor.organization_id;
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    let Some(worker) = load_worker(&mut conn, org, worker_id).await? else {
        return Ok(Vec::new());
    };
    let rows = sqlx::query_as::<_, MyPolicyRow>(
        "SELECT p.id AS policy_id, p.worker_types, pv.title, pv.body, p.version,
                p.requires_signature, a.acknowledged_at
         FROM policies p
         JOIN policy_versions pv ON pv.policy_id = p.id AND pv.version = p.version
         LEFT JOIN policy_acknowledgements a
                ON a.policy_id = p.id AND a.policy_version = p.version AND a.worker_id = ?
         WHERE p.organization_id = ? AND p.status = 'published'
         ORDER BY pv.title",
    )
    .bind(worker_id)
    .bind(org)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;
    let mut out = Vec::new();
    for r in rows {
        let types: Vec<WorkerType> =
            serde_json::from_str(&r.worker_types).map_err(Error::internal)?;
        if !policy_applies(&types, worker.worker_type, worker.status) {
            continue;
        }
        out.push(MyPolicy {
            policy_id: r.policy_id,
            title: r.title,
            version: r.version,
            html: render_html(&r.body, &Default::default()),
            requires_signature: r.requires_signature,
            acknowledged_at: r.acknowledged_at,
        });
    }
    Ok(out)
}

/// Records the worker's acknowledgement of the current version. Humans with a linked worker only.
///
/// The version must be current (Conflict otherwise) and not yet acknowledged (Conflict). A plain
/// policy needs the box ticked. A policy with `requires_signature` also records an e-signature whose
/// typed name must equal the worker's legal name. Open onboarding tasks for this policy become done.
/// `client` is `(ip, user_agent)`.
pub async fn acknowledge(
    store: &Store,
    actor: &Actor,
    policy_id: Uuid,
    input: AcknowledgeInput,
    client: (String, String),
) -> Result<PolicyAcknowledgement> {
    if !actor.is_human() {
        return Err(Error::Forbidden(
            "only a person can acknowledge a policy".into(),
        ));
    }
    let Some(worker_id) = actor.worker_id else {
        return Err(Error::Forbidden(
            "only a worker can acknowledge a policy".into(),
        ));
    };
    let org = actor.organization_id;
    let mut tx = store.begin().await?;
    let policy = load_policy(&mut tx, org, policy_id).await?;
    let worker = load_worker(&mut tx, org, worker_id)
        .await?
        .ok_or(Error::NotFound("worker"))?;
    if policy.status != PolicyStatus::Published
        || !policy_applies(&policy.worker_types, worker.worker_type, worker.status)
    {
        return Err(Error::NotFound(POLICY));
    }
    if input.version != policy.version {
        return Err(Error::Conflict(format!(
            "policy is at version {}, not {}",
            policy.version, input.version
        )));
    }
    let already: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM policy_acknowledgements
         WHERE organization_id = ? AND policy_id = ? AND policy_version = ? AND worker_id = ?",
    )
    .bind(org)
    .bind(policy_id)
    .bind(policy.version)
    .bind(worker_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(db_err)?;
    if already > 0 {
        return Err(Error::Conflict("already acknowledged this version".into()));
    }

    let (version_title, version_body): (String, String) = sqlx::query_as(
        "SELECT title, body FROM policy_versions WHERE policy_id = ? AND version = ?",
    )
    .bind(policy_id)
    .bind(policy.version)
    .fetch_one(&mut *tx)
    .await
    .map_err(db_err)?;

    let signature_id = if policy.requires_signature {
        let sig = record_signature_in_tx(
            &mut tx,
            actor,
            SignatureRecord {
                organization_id: org,
                subject_type: "policy",
                subject_id: policy_id,
                signer_user_id: Some(actor.user_id),
                signer_name: worker.name.clone(),
                signer_email: worker.email.clone(),
                input: SignInput {
                    typed_name: input.typed_name.clone().unwrap_or_default(),
                    consent: input.consent,
                },
                ip: client.0.clone(),
                user_agent: client.1.clone(),
                document_title: version_title,
                document: version_body.into_bytes(),
            },
        )
        .await?;
        Some(sig.id)
    } else {
        validate_plain_acknowledgement(&input)?;
        None
    };

    let t = now();
    let ack = PolicyAcknowledgement {
        id: new_id(),
        organization_id: org,
        policy_id,
        policy_version: policy.version,
        worker_id,
        user_id: actor.user_id,
        signature_id,
        acknowledged_at: t,
    };
    sqlx::query(
        "INSERT INTO policy_acknowledgements
         (id, organization_id, policy_id, policy_version, worker_id, user_id, signature_id, acknowledged_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(ack.id)
    .bind(ack.organization_id)
    .bind(ack.policy_id)
    .bind(ack.policy_version)
    .bind(ack.worker_id)
    .bind(ack.user_id)
    .bind(ack.signature_id)
    .bind(ack.acknowledged_at)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    audit::record(
        &mut tx,
        actor,
        "acknowledge",
        ACKNOWLEDGEMENT,
        ack.id,
        None::<&()>,
        Some(&ack),
    )
    .await?;

    let task_ids: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM onboarding_tasks
         WHERE organization_id = ? AND worker_id = ? AND policy_id = ? AND status = 'open'",
    )
    .bind(org)
    .bind(worker_id)
    .bind(policy_id)
    .fetch_all(&mut *tx)
    .await
    .map_err(db_err)?;
    for task_id in task_ids {
        sqlx::query(
            "UPDATE onboarding_tasks SET status = 'done', completed_by = ?, completed_at = ?, updated_at = ?
             WHERE organization_id = ? AND id = ? AND status = 'open'",
        )
        .bind(actor.user_id)
        .bind(t)
        .bind(t)
        .bind(org)
        .bind(task_id)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        audit::record(
            &mut tx,
            actor,
            "complete",
            ONBOARDING_TASK,
            task_id,
            None::<&()>,
            Some(&json!({ "status": "done", "policy_id": policy_id, "policy_version": policy.version })),
        )
        .await?;
    }
    tx.commit().await.map_err(db_err)?;
    Ok(ack)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::organization::{create_legal_employer, create_work_location};
    use crate::signatures::get_signature;
    use crate::testing::{actor_with, setup};
    use crate::users::{NewUser, authenticate, create_token, create_user};
    use crate::workers::create_worker;
    use hrms_core::auth::{AccessRole, ActorType};
    use hrms_core::organization::{Address, NewLegalEmployer, NewWorkLocation};
    use hrms_core::workers::{ContractorEntity, FlsaStatus, NewWorker, WorkerStatus, WorkerType};

    fn sample_policy(types: Vec<WorkerType>) -> NewPolicy {
        NewPolicy {
            title: "Remote work".into(),
            body: "Work from anywhere.\n\nTell your manager first.".into(),
            worker_types: types,
            required_at_onboarding: true,
            requires_signature: false,
        }
    }

    fn client() -> (String, String) {
        ("203.0.113.7".into(), "test-agent".into())
    }

    fn ack(version: i32) -> AcknowledgeInput {
        AcknowledgeInput {
            version,
            typed_name: None,
            consent: true,
        }
    }

    /// An employer, a location, an employee and a contractor. Returns their worker ids.
    async fn fixture(store: &Store, owner: &Actor) -> (Uuid, Uuid, Uuid) {
        let address = Address {
            line1: "1 Main St".into(),
            line2: None,
            city: "Orlando".into(),
            state: "FL".into(),
            postal_code: "32801".into(),
        };
        let employer = create_legal_employer(
            store,
            owner,
            NewLegalEmployer {
                name: format!("Studio LLC {}", new_id()),
                ein: None,
                address: address.clone(),
            },
        )
        .await
        .unwrap();
        let location = create_work_location(
            store,
            owner,
            NewWorkLocation {
                legal_employer_id: employer.id,
                name: "HQ".into(),
                address,
                time_zone: "America/New_York".into(),
            },
        )
        .await
        .unwrap();
        let worker = |first: &str, worker_type: WorkerType| NewWorker {
            legal_first_name: first.into(),
            legal_middle_name: None,
            legal_last_name: "Lovelace".into(),
            preferred_name: None,
            email: None,
            phone: None,
            address: None,
            custom_fields: Default::default(),
            worker_type,
            status: WorkerStatus::Candidate,
            legal_employer_id: employer.id,
            home_location_id: Some(location.id),
            department_id: None,
            manager_id: None,
            // FLSA status applies to employees only; contractor entity to contractors only.
            flsa_status: (worker_type == WorkerType::Employee).then_some(FlsaStatus::NonExempt),
            contractor_entity: (worker_type == WorkerType::Contractor)
                .then_some(ContractorEntity::Individual),
            business_name: None,
            start_date: None,
            end_date: None,
        };
        let employee = create_worker(store, owner, worker("Ada", WorkerType::Employee))
            .await
            .unwrap();
        let contractor = create_worker(store, owner, worker("Grace", WorkerType::Contractor))
            .await
            .unwrap();
        (employee.id, contractor.id, employer.id)
    }

    /// A user linked to the worker, signed in as a person.
    async fn worker_actor(
        store: &Store,
        owner: &Actor,
        worker_id: Uuid,
        role: AccessRole,
    ) -> Actor {
        let u = create_user(
            store,
            owner,
            NewUser {
                email: format!("{}@test.dev", new_id()),
                display_name: "Worker".into(),
                password: None,
                roles: vec![role],
                worker_id: Some(worker_id),
            },
        )
        .await
        .unwrap();
        let t = create_token(store, owner, u.id, "test", ActorType::User)
            .await
            .unwrap();
        authenticate(store, &t).await.unwrap()
    }

    async fn notification_count(store: &Store, user: &Actor) -> i64 {
        sqlx::query_scalar(
            "SELECT COUNT(*) FROM notifications WHERE user_id = ? AND kind = 'policy'",
        )
        .bind(user.user_id)
        .fetch_one(&store.pool)
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn create_update_publish_and_archive_with_audit() {
        let (store, owner) = setup().await;
        let p = create_policy(&store, &owner, sample_policy(vec![WorkerType::Employee]))
            .await
            .unwrap();
        assert_eq!(p.status, PolicyStatus::Draft);
        assert_eq!(p.version, 0);
        assert_eq!(get_policy(&store, &owner, p.id).await.unwrap(), p);
        assert_eq!(
            list_policies(&store, &owner).await.unwrap(),
            vec![p.clone()]
        );

        let updated = update_policy(
            &store,
            &owner,
            p.id,
            UpdatePolicy {
                title: Some("Remote work v2".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(updated.title, "Remote work v2");

        let v1 = publish_policy(&store, &owner, p.id).await.unwrap();
        assert_eq!(v1.version, 1);
        assert_eq!(v1.status, PolicyStatus::Published);
        assert!(v1.published_at.is_some());

        let archived = archive_policy(&store, &owner, p.id).await.unwrap();
        assert_eq!(archived.status, PolicyStatus::Archived);
        assert!(matches!(
            publish_policy(&store, &owner, p.id).await,
            Err(Error::Conflict(_))
        ));
        assert!(matches!(
            archive_policy(&store, &owner, p.id).await,
            Err(Error::Conflict(_))
        ));

        let log = audit::list(
            &store,
            &owner,
            &audit::AuditQuery {
                entity_id: Some(p.id),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let actions: Vec<_> = log.iter().map(|l| l.action.as_str()).collect();
        assert_eq!(actions, ["archive", "publish", "update", "create"]);
    }

    #[tokio::test]
    async fn validation_and_permissions() {
        let (store, owner) = setup().await;
        let blank = NewPolicy {
            title: " ".into(),
            ..sample_policy(vec![WorkerType::Employee])
        };
        assert!(matches!(
            create_policy(&store, &owner, blank).await,
            Err(Error::Validation(_))
        ));
        let no_types = sample_policy(vec![]);
        assert!(matches!(
            create_policy(&store, &owner, no_types).await,
            Err(Error::Validation(_))
        ));

        let manager = actor_with(&store, &owner, &[AccessRole::Manager]).await;
        assert!(matches!(
            create_policy(&store, &manager, sample_policy(vec![WorkerType::Employee])).await,
            Err(Error::Forbidden(_))
        ));
        let p = create_policy(&store, &owner, sample_policy(vec![WorkerType::Employee]))
            .await
            .unwrap();
        assert!(matches!(
            publish_policy(&store, &manager, p.id).await,
            Err(Error::Forbidden(_))
        ));
    }

    #[tokio::test]
    async fn other_organizations_are_invisible() {
        let (store, owner) = setup().await;
        let p = create_policy(&store, &owner, sample_policy(vec![WorkerType::Employee]))
            .await
            .unwrap();
        let other = Actor {
            organization_id: new_id(),
            ..owner.clone()
        };
        assert!(matches!(
            get_policy(&store, &other, p.id).await,
            Err(Error::NotFound(_))
        ));
        assert!(matches!(
            publish_policy(&store, &other, p.id).await,
            Err(Error::NotFound(_))
        ));
        assert!(list_policies(&store, &other).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn publish_notifies_applicable_worker_and_my_policies_shows_it() {
        let (store, owner) = setup().await;
        let (employee, contractor, _) = fixture(&store, &owner).await;
        let employee_user = worker_actor(&store, &owner, employee, AccessRole::Employee).await;
        let contractor_user =
            worker_actor(&store, &owner, contractor, AccessRole::Contractor).await;
        let p = create_policy(&store, &owner, sample_policy(vec![WorkerType::Employee]))
            .await
            .unwrap();
        publish_policy(&store, &owner, p.id).await.unwrap();

        assert_eq!(notification_count(&store, &employee_user).await, 1);
        assert_eq!(notification_count(&store, &contractor_user).await, 0);

        let mine = my_policies(&store, &employee_user).await.unwrap();
        assert_eq!(mine.len(), 1);
        assert_eq!(mine[0].version, 1);
        assert_eq!(mine[0].acknowledged_at, None);
        assert!(mine[0].html.contains("Work from anywhere."));
        assert!(mine[0].html.contains("<p>"));

        // The contractor does not see an employee-only policy.
        assert!(
            my_policies(&store, &contractor_user)
                .await
                .unwrap()
                .is_empty()
        );

        // An agent cannot read its policies as a person would.
        let agent = Actor {
            actor_type: ActorType::Agent,
            ..employee_user.clone()
        };
        assert!(matches!(
            my_policies(&store, &agent).await,
            Err(Error::Forbidden(_))
        ));
    }

    #[tokio::test]
    async fn plain_acknowledgement_versions_and_conflicts() {
        let (store, owner) = setup().await;
        let (employee, _, _) = fixture(&store, &owner).await;
        let user = worker_actor(&store, &owner, employee, AccessRole::Employee).await;
        let p = create_policy(&store, &owner, sample_policy(vec![WorkerType::Employee]))
            .await
            .unwrap();
        publish_policy(&store, &owner, p.id).await.unwrap();

        // Must tick the box.
        let unticked = AcknowledgeInput {
            consent: false,
            ..ack(1)
        };
        assert!(matches!(
            acknowledge(&store, &user, p.id, unticked, client()).await,
            Err(Error::Validation(_))
        ));

        let a = acknowledge(&store, &user, p.id, ack(1), client())
            .await
            .unwrap();
        assert_eq!(a.policy_version, 1);
        assert_eq!(a.signature_id, None);
        assert_eq!(a.user_id, user.user_id);
        assert!(matches!(
            acknowledge(&store, &user, p.id, ack(1), client()).await,
            Err(Error::Conflict(_))
        ));
        let mine = my_policies(&store, &user).await.unwrap();
        assert!(mine[0].acknowledged_at.is_some());

        // Publishing v2 means acknowledging again.
        publish_policy(&store, &owner, p.id).await.unwrap();
        let status = acknowledgement_status(&store, &owner, p.id).await.unwrap();
        assert_eq!(status.len(), 1);
        assert_eq!(status[0].name, "Ada Lovelace");
        assert_eq!(status[0].acknowledged_at, None);
        assert!(matches!(
            acknowledge(&store, &user, p.id, ack(1), client()).await,
            Err(Error::Conflict(_))
        ));
        acknowledge(&store, &user, p.id, ack(2), client())
            .await
            .unwrap();
        let status = acknowledgement_status(&store, &owner, p.id).await.unwrap();
        assert!(status[0].acknowledged_at.is_some());
    }

    #[tokio::test]
    async fn signature_policy_checks_legal_name_and_records_signature() {
        let (store, owner) = setup().await;
        let (employee, _, _) = fixture(&store, &owner).await;
        let user = worker_actor(&store, &owner, employee, AccessRole::Employee).await;
        let mut input = sample_policy(vec![WorkerType::Employee]);
        input.requires_signature = true;
        let p = create_policy(&store, &owner, input).await.unwrap();
        publish_policy(&store, &owner, p.id).await.unwrap();

        let wrong = AcknowledgeInput {
            version: 1,
            typed_name: Some("Ada Byron".into()),
            consent: true,
        };
        assert!(matches!(
            acknowledge(&store, &user, p.id, wrong, client()).await,
            Err(Error::Validation(_))
        ));
        // A failed attempt leaves no acknowledgement behind.
        assert!(
            my_policies(&store, &user).await.unwrap()[0]
                .acknowledged_at
                .is_none()
        );

        let right = AcknowledgeInput {
            version: 1,
            typed_name: Some("  ada   LOVELACE ".into()),
            consent: true,
        };
        let a = acknowledge(&store, &user, p.id, right, client())
            .await
            .unwrap();
        let sig_id = a.signature_id.expect("a signature was recorded");
        let sig = get_signature(&store, &user, sig_id).await.unwrap();
        assert_eq!(sig.subject_type, "policy");
        assert_eq!(sig.subject_id, p.id);
        assert_eq!(sig.document_title, "Remote work");
        assert_eq!(sig.typed_name, "ada   LOVELACE");
    }

    #[tokio::test]
    async fn wrong_version_and_non_applicable_workers_are_rejected() {
        let (store, owner) = setup().await;
        let (employee, contractor, _) = fixture(&store, &owner).await;
        let user = worker_actor(&store, &owner, employee, AccessRole::Employee).await;
        let p = create_policy(&store, &owner, sample_policy(vec![WorkerType::Employee]))
            .await
            .unwrap();
        // Not published yet: nothing to acknowledge.
        assert!(matches!(
            acknowledge(&store, &user, p.id, ack(1), client()).await,
            Err(Error::NotFound(_))
        ));
        publish_policy(&store, &owner, p.id).await.unwrap();
        assert!(matches!(
            acknowledge(&store, &user, p.id, ack(3), client()).await,
            Err(Error::Conflict(_))
        ));

        let contractor_user =
            worker_actor(&store, &owner, contractor, AccessRole::Contractor).await;
        assert!(matches!(
            acknowledge(&store, &contractor_user, p.id, ack(1), client()).await,
            Err(Error::NotFound(_))
        ));
        // A person with no linked worker has nothing to acknowledge.
        assert!(matches!(
            acknowledge(&store, &owner, p.id, ack(1), client()).await,
            Err(Error::Forbidden(_))
        ));
    }

    #[tokio::test]
    async fn agents_cannot_acknowledge() {
        let (store, owner) = setup().await;
        let (employee, _, _) = fixture(&store, &owner).await;
        let user = worker_actor(&store, &owner, employee, AccessRole::Employee).await;
        let p = create_policy(&store, &owner, sample_policy(vec![WorkerType::Employee]))
            .await
            .unwrap();
        publish_policy(&store, &owner, p.id).await.unwrap();
        let agent = Actor {
            actor_type: ActorType::Agent,
            ..user
        };
        assert!(matches!(
            acknowledge(&store, &agent, p.id, ack(1), client()).await,
            Err(Error::Forbidden(_))
        ));
    }

    #[tokio::test]
    async fn acknowledging_completes_open_onboarding_task_for_the_policy() {
        let (store, owner) = setup().await;
        let (employee, _, _) = fixture(&store, &owner).await;
        let user = worker_actor(&store, &owner, employee, AccessRole::Employee).await;
        let p = create_policy(&store, &owner, sample_policy(vec![WorkerType::Employee]))
            .await
            .unwrap();
        publish_policy(&store, &owner, p.id).await.unwrap();

        let checklist = new_id();
        let task = new_id();
        let t = now();
        sqlx::query(
            "INSERT INTO onboarding_checklists (id, organization_id, worker_id, status, start_date, state, created_by, created_at)
             VALUES (?, ?, ?, 'open', '2026-01-05', 'FL', ?, ?)",
        )
        .bind(checklist)
        .bind(owner.organization_id)
        .bind(employee)
        .bind(owner.user_id)
        .bind(t)
        .execute(&store.pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO onboarding_tasks (id, organization_id, checklist_id, worker_id, position, key, title, kind, assignee, policy_id, status, created_at, updated_at)
             VALUES (?, ?, ?, ?, 1, 'policy', 'Read remote work policy', 'acknowledgement', 'worker', ?, 'open', ?, ?)",
        )
        .bind(task)
        .bind(owner.organization_id)
        .bind(checklist)
        .bind(employee)
        .bind(p.id)
        .bind(t)
        .bind(t)
        .execute(&store.pool)
        .await
        .unwrap();

        acknowledge(&store, &user, p.id, ack(1), client())
            .await
            .unwrap();
        let (status, completed_by): (String, Option<Uuid>) =
            sqlx::query_as("SELECT status, completed_by FROM onboarding_tasks WHERE id = ?")
                .bind(task)
                .fetch_one(&store.pool)
                .await
                .unwrap();
        assert_eq!(status, "done");
        assert_eq!(completed_by, Some(user.user_id));
    }
}
