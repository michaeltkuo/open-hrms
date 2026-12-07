//! Corrective actions and PIPs (WP-502; FBK-6).
//!
//! Permissions:
//! - Writes (create, edit a draft, issue, close) need `FeedbackWrite`.
//! - Reads need `FeedbackRead`, unless the actor is the worker (`actor.is_self`). A reader sees an
//!   action when they are HR or an owner, or when they created it (the issuing manager). The worker
//!   sees their own actions once they are issued; drafts are invisible to the worker.
//! - Acknowledgement is for the worker only, and only by a person (not an agent token). It records
//!   a signature (WP-204) over the action text.
//! - Only employees can receive a corrective action.
//!
//! Every function takes its own connection or transaction. Read helpers use the pool and release
//! the connection before a transaction starts (the in-memory test store has one connection).
use chrono::{DateTime, NaiveDate, Utc};
use hrms_core::auth::{AccessRole, Actor, Permission};
use hrms_core::corrective::*;
use hrms_core::ids::new_id;
use hrms_core::notifications::NewNotification;
use hrms_core::signatures::SignInput;
use hrms_core::workers::WorkerType;
use hrms_core::{Error, FieldError, Result};
use serde_json::json;
use sqlx::sqlite::SqliteConnection;
use uuid::Uuid;

use crate::Store;
use crate::audit;
use crate::db::{Tx, db_err, now};
use crate::notifications::notify;
use crate::signatures::{SignatureRecord, record_signature_in_tx};
use crate::webhooks::emit;

const ACTION: &str = "corrective_action";
const WORKER: &str = "worker";
const SUBJECT_TYPE: &str = "corrective_action";
const EVENT_ISSUED: &str = "corrective_action.issued";

fn corrupt(what: &str) -> Error {
    Error::Internal(format!("corrupt {what} in database"))
}

/// HR and owners see every corrective action in the organization.
fn is_hr(actor: &Actor) -> bool {
    actor.roles.contains(&AccessRole::HrAdmin) || actor.roles.contains(&AccessRole::Owner)
}

/// Whether the actor may read this action (see the module comment).
fn can_read(actor: &Actor, a: &CorrectiveAction) -> bool {
    (actor.has(Permission::FeedbackRead) && (is_hr(actor) || a.created_by == actor.user_id))
        || (actor.is_self(a.worker_id) && a.status != CorrectiveStatus::Draft)
}

// ---------- rows ----------

#[derive(sqlx::FromRow)]
struct ActionRow {
    id: Uuid,
    organization_id: Uuid,
    worker_id: Uuid,
    level: String,
    incident_date: NaiveDate,
    summary: String,
    details: String,
    expectations: String,
    consequences: String,
    pip_start: Option<NaiveDate>,
    pip_end: Option<NaiveDate>,
    status: String,
    issued_at: Option<DateTime<Utc>>,
    issued_by: Option<Uuid>,
    acknowledged_at: Option<DateTime<Utc>>,
    signature_id: Option<Uuid>,
    worker_comment: Option<String>,
    outcome: Option<String>,
    closed_at: Option<DateTime<Utc>>,
    created_by: Uuid,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl TryFrom<ActionRow> for CorrectiveAction {
    type Error = Error;
    fn try_from(r: ActionRow) -> Result<Self> {
        Ok(CorrectiveAction {
            id: r.id,
            organization_id: r.organization_id,
            worker_id: r.worker_id,
            level: CorrectiveLevel::parse(&r.level).ok_or_else(|| corrupt("corrective level"))?,
            incident_date: r.incident_date,
            summary: r.summary,
            details: r.details,
            expectations: r.expectations,
            consequences: r.consequences,
            pip_start: r.pip_start,
            pip_end: r.pip_end,
            status: CorrectiveStatus::parse(&r.status).ok_or_else(|| corrupt("status"))?,
            issued_at: r.issued_at,
            issued_by: r.issued_by,
            acknowledged_at: r.acknowledged_at,
            signature_id: r.signature_id,
            worker_comment: r.worker_comment,
            outcome: match r.outcome {
                Some(o) => Some(PipOutcome::parse(&o).ok_or_else(|| corrupt("outcome"))?),
                None => None,
            },
            closed_at: r.closed_at,
            created_by: r.created_by,
            created_at: r.created_at,
            updated_at: r.updated_at,
        })
    }
}

const ACTION_COLS: &str = "id, organization_id, worker_id, level, incident_date, summary, details, expectations, consequences, pip_start, pip_end, status, issued_at, issued_by, acknowledged_at, signature_id, worker_comment, outcome, closed_at, created_by, created_at, updated_at";

async fn load(conn: &mut SqliteConnection, org: Uuid, id: Uuid) -> Result<CorrectiveAction> {
    let row = sqlx::query_as::<_, ActionRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {ACTION_COLS} FROM corrective_actions WHERE organization_id = ? AND id = ?"
    )))
    .bind(org)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)?
    .ok_or(Error::NotFound(ACTION))?;
    row.try_into()
}

async fn insert(tx: &mut Tx, a: &CorrectiveAction) -> Result<()> {
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "INSERT INTO corrective_actions ({ACTION_COLS}) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"
    )))
    .bind(a.id)
    .bind(a.organization_id)
    .bind(a.worker_id)
    .bind(a.level.as_str())
    .bind(a.incident_date)
    .bind(&a.summary)
    .bind(&a.details)
    .bind(&a.expectations)
    .bind(&a.consequences)
    .bind(a.pip_start)
    .bind(a.pip_end)
    .bind(a.status.as_str())
    .bind(a.issued_at)
    .bind(a.issued_by)
    .bind(a.acknowledged_at)
    .bind(a.signature_id)
    .bind(&a.worker_comment)
    .bind(a.outcome.map(PipOutcome::as_str))
    .bind(a.closed_at)
    .bind(a.created_by)
    .bind(a.created_at)
    .bind(a.updated_at)
    .execute(&mut **tx)
    .await
    .map_err(db_err)?;
    Ok(())
}

/// Writes every mutable column of the action.
async fn save(tx: &mut Tx, org: Uuid, a: &CorrectiveAction) -> Result<()> {
    sqlx::query(
        "UPDATE corrective_actions SET level = ?, incident_date = ?, summary = ?, details = ?,
         expectations = ?, consequences = ?, pip_start = ?, pip_end = ?, status = ?, issued_at = ?,
         issued_by = ?, acknowledged_at = ?, signature_id = ?, worker_comment = ?, outcome = ?,
         closed_at = ?, updated_at = ? WHERE organization_id = ? AND id = ?",
    )
    .bind(a.level.as_str())
    .bind(a.incident_date)
    .bind(&a.summary)
    .bind(&a.details)
    .bind(&a.expectations)
    .bind(&a.consequences)
    .bind(a.pip_start)
    .bind(a.pip_end)
    .bind(a.status.as_str())
    .bind(a.issued_at)
    .bind(a.issued_by)
    .bind(a.acknowledged_at)
    .bind(a.signature_id)
    .bind(&a.worker_comment)
    .bind(a.outcome.map(PipOutcome::as_str))
    .bind(a.closed_at)
    .bind(a.updated_at)
    .bind(org)
    .bind(a.id)
    .execute(&mut **tx)
    .await
    .map_err(db_err)?;
    Ok(())
}

/// Name, email and type of a worker in the organization, or NotFound.
struct WorkerInfo {
    worker_type: WorkerType,
    name: String,
    email: Option<String>,
}

async fn worker_info(
    conn: &mut SqliteConnection,
    org: Uuid,
    worker_id: Uuid,
) -> Result<WorkerInfo> {
    let row: Option<(String, String, String, Option<String>)> = sqlx::query_as(
        "SELECT worker_type, legal_first_name, legal_last_name, email FROM workers
         WHERE organization_id = ? AND id = ?",
    )
    .bind(org)
    .bind(worker_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)?;
    let (ty, first, last, email) = row.ok_or(Error::NotFound(WORKER))?;
    Ok(WorkerInfo {
        worker_type: WorkerType::parse(&ty).ok_or_else(|| corrupt("worker type"))?,
        name: format!("{first} {last}"),
        email,
    })
}

/// Corrective actions are for employees only (contractors are refused with a validation error).
fn require_employee(worker_type: WorkerType) -> Result<()> {
    if worker_type == WorkerType::Employee {
        Ok(())
    } else {
        Err(Error::Validation(vec![FieldError::new(
            "worker_id",
            "must be an employee",
        )]))
    }
}

/// Reading a worker's list or a single action: the worker themself needs no permission,
/// everyone else needs `FeedbackRead`.
fn require_read_path(actor: &Actor, worker_id: Uuid) -> Result<()> {
    if actor.is_self(worker_id) {
        Ok(())
    } else {
        actor.require(Permission::FeedbackRead)
    }
}

// ---------- public service functions ----------

/// Creates a draft corrective action for an employee. Drafts are visible only to HR and the author.
pub async fn create_corrective_action(
    store: &Store,
    actor: &Actor,
    worker_id: Uuid,
    input: NewCorrectiveAction,
) -> Result<CorrectiveAction> {
    actor.require(Permission::FeedbackWrite)?;
    validate_new_corrective_action(&input)?;
    let org = actor.organization_id;
    let mut tx = store.begin().await?;
    let worker = worker_info(&mut tx, org, worker_id).await?;
    require_employee(worker.worker_type)?;
    let t = now();
    let a = CorrectiveAction {
        id: new_id(),
        organization_id: org,
        worker_id,
        level: input.level,
        incident_date: input.incident_date,
        summary: input.summary.trim().to_string(),
        details: input.details.trim().to_string(),
        expectations: input.expectations.trim().to_string(),
        consequences: input.consequences.trim().to_string(),
        pip_start: input.pip_start,
        pip_end: input.pip_end,
        status: CorrectiveStatus::Draft,
        issued_at: None,
        issued_by: None,
        acknowledged_at: None,
        signature_id: None,
        worker_comment: None,
        outcome: None,
        closed_at: None,
        created_by: actor.user_id,
        created_at: t,
        updated_at: t,
    };
    insert(&mut tx, &a).await?;
    audit::record(
        &mut tx,
        actor,
        "create",
        ACTION,
        a.id,
        None::<&()>,
        Some(&a),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(a)
}

/// One corrective action. Other readers than HR, the author and the worker get NotFound.
pub async fn get_corrective_action(
    store: &Store,
    actor: &Actor,
    id: Uuid,
) -> Result<CorrectiveAction> {
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    let a = load(&mut conn, actor.organization_id, id).await?;
    require_read_path(actor, a.worker_id)?;
    if !can_read(actor, &a) {
        return Err(Error::NotFound(ACTION));
    }
    Ok(a)
}

/// The actions for one worker that the actor may read, oldest first.
pub async fn list_corrective_actions(
    store: &Store,
    actor: &Actor,
    worker_id: Uuid,
) -> Result<Vec<CorrectiveAction>> {
    require_read_path(actor, worker_id)?;
    let org = actor.organization_id;
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    worker_info(&mut conn, org, worker_id).await?;
    let rows = sqlx::query_as::<_, ActionRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {ACTION_COLS} FROM corrective_actions
         WHERE organization_id = ? AND worker_id = ? ORDER BY created_at, id"
    )))
    .bind(org)
    .bind(worker_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;
    let mut out = Vec::new();
    for r in rows {
        let a: CorrectiveAction = r.try_into()?;
        if can_read(actor, &a) {
            out.push(a);
        }
    }
    Ok(out)
}

/// Edits a draft. Issued, acknowledged and closed actions are fixed.
pub async fn update_corrective_action(
    store: &Store,
    actor: &Actor,
    id: Uuid,
    input: UpdateCorrectiveAction,
) -> Result<CorrectiveAction> {
    actor.require(Permission::FeedbackWrite)?;
    let org = actor.organization_id;
    let mut tx = store.begin().await?;
    let before = load(&mut tx, org, id).await?;
    if !can_read(actor, &before) {
        return Err(Error::NotFound(ACTION));
    }
    if before.status != CorrectiveStatus::Draft {
        return Err(Error::Conflict("only a draft can be changed".into()));
    }
    let merged = NewCorrectiveAction {
        level: input.level.unwrap_or(before.level),
        incident_date: input.incident_date.unwrap_or(before.incident_date),
        summary: input.summary.unwrap_or_else(|| before.summary.clone()),
        details: input.details.unwrap_or_else(|| before.details.clone()),
        expectations: input
            .expectations
            .unwrap_or_else(|| before.expectations.clone()),
        consequences: input
            .consequences
            .unwrap_or_else(|| before.consequences.clone()),
        pip_start: input.pip_start.unwrap_or(before.pip_start),
        pip_end: input.pip_end.unwrap_or(before.pip_end),
    };
    validate_new_corrective_action(&merged)?;
    let after = CorrectiveAction {
        level: merged.level,
        incident_date: merged.incident_date,
        summary: merged.summary.trim().to_string(),
        details: merged.details.trim().to_string(),
        expectations: merged.expectations.trim().to_string(),
        consequences: merged.consequences.trim().to_string(),
        pip_start: merged.pip_start,
        pip_end: merged.pip_end,
        updated_at: now(),
        ..before.clone()
    };
    save(&mut tx, org, &after).await?;
    audit::record(
        &mut tx,
        actor,
        "update",
        ACTION,
        id,
        Some(&before),
        Some(&after),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(after)
}

/// Issues a draft: it becomes visible to the worker, who is notified in the app. Emits
/// `corrective_action.issued` (ids only).
pub async fn issue_corrective_action(
    store: &Store,
    actor: &Actor,
    id: Uuid,
) -> Result<CorrectiveAction> {
    actor.require(Permission::FeedbackWrite)?;
    let org = actor.organization_id;
    let mut tx = store.begin().await?;
    let before = load(&mut tx, org, id).await?;
    if !can_read(actor, &before) {
        return Err(Error::NotFound(ACTION));
    }
    if before.status != CorrectiveStatus::Draft {
        return Err(Error::Conflict("only a draft can be issued".into()));
    }
    let t = now();
    let after = CorrectiveAction {
        status: CorrectiveStatus::Issued,
        issued_at: Some(t),
        issued_by: Some(actor.user_id),
        updated_at: t,
        ..before.clone()
    };
    save(&mut tx, org, &after).await?;
    audit::record(
        &mut tx,
        actor,
        "issue",
        ACTION,
        id,
        Some(&before),
        Some(&after),
    )
    .await?;
    let users: Vec<(Uuid,)> = sqlx::query_as(
        "SELECT id FROM users WHERE organization_id = ? AND worker_id = ? AND active = 1 ORDER BY id",
    )
    .bind(org)
    .bind(before.worker_id)
    .fetch_all(&mut *tx)
    .await
    .map_err(db_err)?;
    for (user_id,) in users {
        notify(
            &mut tx,
            NewNotification {
                organization_id: org,
                user_id: Some(user_id),
                email_to: None,
                kind: EVENT_ISSUED.into(),
                title: "A corrective action was issued to you".into(),
                body: "Review the notice and acknowledge that you received it.".into(),
                link: Some("/me/corrective".into()),
            },
        )
        .await?;
    }
    emit(
        &mut tx,
        org,
        EVENT_ISSUED,
        json!({ "id": id, "worker_id": before.worker_id }),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(after)
}

/// The worker acknowledges an issued action. Records a signature over the action text (subject
/// `corrective_action`). Receipt, not agreement: the response says so in `note`.
/// `client` is `(ip, user_agent)`.
pub async fn acknowledge_corrective_action(
    store: &Store,
    actor: &Actor,
    id: Uuid,
    input: AcknowledgeCorrectiveAction,
    client: (String, String),
) -> Result<AcknowledgedCorrectiveAction> {
    if !actor.is_human() {
        return Err(Error::Forbidden(
            "only a person can acknowledge a corrective action".into(),
        ));
    }
    let Some(worker_id) = actor.worker_id else {
        return Err(Error::Forbidden(
            "only the worker can acknowledge a corrective action".into(),
        ));
    };
    validate_acknowledge(&input)?;
    let org = actor.organization_id;
    let mut tx = store.begin().await?;
    let before = load(&mut tx, org, id).await?;
    if before.worker_id != worker_id || before.status == CorrectiveStatus::Draft {
        return Err(Error::NotFound(ACTION));
    }
    if before.status != CorrectiveStatus::Issued {
        return Err(Error::Conflict(
            "this corrective action is not awaiting acknowledgement".into(),
        ));
    }
    let worker = worker_info(&mut tx, org, worker_id).await?;
    let t = now();
    let after = CorrectiveAction {
        status: CorrectiveStatus::Acknowledged,
        acknowledged_at: Some(t),
        worker_comment: input.comment.clone(),
        updated_at: t,
        ..before.clone()
    };
    let sig = record_signature_in_tx(
        &mut tx,
        actor,
        SignatureRecord {
            organization_id: org,
            subject_type: SUBJECT_TYPE,
            subject_id: id,
            signer_user_id: Some(actor.user_id),
            signer_name: worker.name,
            signer_email: worker.email,
            input: SignInput {
                typed_name: input.typed_name,
                consent: input.consent,
            },
            ip: client.0,
            user_agent: client.1,
            document_title: format!("Corrective action ({})", before.level.as_str()),
            document: signed_document_text(&before).into_bytes(),
        },
    )
    .await?;
    let after = CorrectiveAction {
        signature_id: Some(sig.id),
        ..after
    };
    save(&mut tx, org, &after).await?;
    audit::record(
        &mut tx,
        actor,
        "acknowledge",
        ACTION,
        id,
        Some(&before),
        Some(&after),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(AcknowledgedCorrectiveAction {
        action: after,
        note: ACKNOWLEDGE_NOTE,
    })
}

/// Closes an issued or acknowledged action. A PIP needs an outcome; other levels take none.
pub async fn close_corrective_action(
    store: &Store,
    actor: &Actor,
    id: Uuid,
    input: CloseCorrectiveAction,
) -> Result<CorrectiveAction> {
    actor.require(Permission::FeedbackWrite)?;
    let org = actor.organization_id;
    let mut tx = store.begin().await?;
    let before = load(&mut tx, org, id).await?;
    if !can_read(actor, &before) {
        return Err(Error::NotFound(ACTION));
    }
    if !matches!(
        before.status,
        CorrectiveStatus::Issued | CorrectiveStatus::Acknowledged
    ) {
        return Err(Error::Conflict(
            "only an issued or acknowledged action can be closed".into(),
        ));
    }
    validate_close(before.level, input.outcome)?;
    let t = now();
    let after = CorrectiveAction {
        status: CorrectiveStatus::Closed,
        outcome: input.outcome,
        closed_at: Some(t),
        updated_at: t,
        ..before.clone()
    };
    save(&mut tx, org, &after).await?;
    audit::record(
        &mut tx,
        actor,
        "close",
        ACTION,
        id,
        Some(&before),
        Some(&after),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(after)
}

/// The actor's own issued (non-draft) corrective actions. Empty when the actor has no worker record.
pub async fn my_corrective_actions(store: &Store, actor: &Actor) -> Result<Vec<CorrectiveAction>> {
    let Some(worker_id) = actor.worker_id else {
        return Ok(Vec::new());
    };
    let rows = sqlx::query_as::<_, ActionRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {ACTION_COLS} FROM corrective_actions
         WHERE organization_id = ? AND worker_id = ? AND status != 'draft' ORDER BY created_at, id"
    )))
    .bind(actor.organization_id)
    .bind(worker_id)
    .fetch_all(&store.pool)
    .await
    .map_err(db_err)?;
    rows.into_iter().map(CorrectiveAction::try_from).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audit::{AuditQuery, list as audit_list};
    use crate::notifications::list_notifications;
    use crate::organization::create_legal_employer;
    use crate::testing::setup;
    use crate::users::{NewUser, authenticate, create_token, create_user};
    use crate::workers::create_worker;
    use hrms_core::auth::ActorType;
    use hrms_core::organization::{Address, NewLegalEmployer};
    use hrms_core::workers::{ContractorEntity, FlsaStatus, NewWorker, WorkerStatus};

    async fn employer(store: &Store, owner: &Actor) -> Uuid {
        create_legal_employer(
            store,
            owner,
            NewLegalEmployer {
                name: format!("Studio LLC {}", new_id()),
                ein: None,
                address: Address {
                    line1: "1 Main St".into(),
                    line2: None,
                    city: "Orlando".into(),
                    state: "FL".into(),
                    postal_code: "32801".into(),
                },
            },
        )
        .await
        .unwrap()
        .id
    }

    async fn worker(store: &Store, owner: &Actor, employer: Uuid, worker_type: WorkerType) -> Uuid {
        let contractor = worker_type == WorkerType::Contractor;
        create_worker(
            store,
            owner,
            NewWorker {
                legal_first_name: "Ana".into(),
                legal_middle_name: None,
                legal_last_name: "Lee".into(),
                preferred_name: None,
                email: Some(format!("{}@test.dev", new_id())),
                phone: None,
                address: None,
                custom_fields: Default::default(),
                worker_type,
                status: WorkerStatus::Candidate,
                legal_employer_id: employer,
                home_location_id: None,
                department_id: None,
                manager_id: None,
                flsa_status: (!contractor).then_some(FlsaStatus::NonExempt),
                contractor_entity: contractor.then_some(ContractorEntity::Individual),
                business_name: None,
                start_date: None,
                end_date: None,
            },
        )
        .await
        .unwrap()
        .id
    }

    /// A user with the given roles, optionally linked to a worker, acting as a person or an agent.
    async fn actor_for(
        store: &Store,
        owner: &Actor,
        roles: &[AccessRole],
        worker_id: Option<Uuid>,
        kind: ActorType,
    ) -> Actor {
        let u = create_user(
            store,
            owner,
            NewUser {
                email: format!("{}@test.dev", new_id()),
                display_name: "Someone".into(),
                password: None,
                roles: roles.to_vec(),
                worker_id,
            },
        )
        .await
        .unwrap();
        let t = create_token(store, owner, u.id, "test", kind)
            .await
            .unwrap();
        authenticate(store, &t).await.unwrap()
    }

    fn client() -> (String, String) {
        ("203.0.113.7".into(), "test-agent".into())
    }

    fn written(summary: &str) -> NewCorrectiveAction {
        NewCorrectiveAction {
            level: CorrectiveLevel::WrittenWarning,
            incident_date: NaiveDate::from_ymd_opt(2026, 3, 2).unwrap(),
            summary: summary.into(),
            details: "Missed the 9:00 start on three days.".into(),
            expectations: "Arrive by 9:00.".into(),
            consequences: "Further action, up to dismissal.".into(),
            pip_start: None,
            pip_end: None,
        }
    }

    fn pip(start: (i32, u32, u32), end: (i32, u32, u32)) -> NewCorrectiveAction {
        NewCorrectiveAction {
            level: CorrectiveLevel::Pip,
            pip_start: NaiveDate::from_ymd_opt(start.0, start.1, start.2),
            pip_end: NaiveDate::from_ymd_opt(end.0, end.1, end.2),
            ..written("Quality of output")
        }
    }

    fn ack(name: &str) -> AcknowledgeCorrectiveAction {
        AcknowledgeCorrectiveAction {
            typed_name: name.into(),
            consent: true,
            comment: None,
        }
    }

    fn is_validation(r: &Result<CorrectiveAction>) -> bool {
        matches!(r, Err(Error::Validation(_)))
    }

    /// An employee, a worker token holder (their user), and an HR actor.
    struct World {
        store: Store,
        owner: Actor,
        hr: Actor,
        manager: Actor,
        worker_actor: Actor,
        worker_id: Uuid,
    }

    async fn world() -> World {
        let (store, owner) = setup().await;
        let e = employer(&store, &owner).await;
        let worker_id = worker(&store, &owner, e, WorkerType::Employee).await;
        let hr = actor_for(
            &store,
            &owner,
            &[AccessRole::HrAdmin],
            None,
            ActorType::User,
        )
        .await;
        let manager = actor_for(
            &store,
            &owner,
            &[AccessRole::Manager],
            None,
            ActorType::User,
        )
        .await;
        let worker_actor = actor_for(
            &store,
            &owner,
            &[AccessRole::Employee],
            Some(worker_id),
            ActorType::User,
        )
        .await;
        World {
            store,
            owner,
            hr,
            manager,
            worker_actor,
            worker_id,
        }
    }

    #[tokio::test]
    async fn draft_issue_acknowledge_close_with_audit() {
        let w = world().await;
        let a = create_corrective_action(&w.store, &w.manager, w.worker_id, written("Late"))
            .await
            .unwrap();
        assert_eq!(a.status, CorrectiveStatus::Draft);
        assert_eq!(
            get_corrective_action(&w.store, &w.manager, a.id)
                .await
                .unwrap(),
            a
        );

        let issued = issue_corrective_action(&w.store, &w.manager, a.id)
            .await
            .unwrap();
        assert_eq!(issued.status, CorrectiveStatus::Issued);
        assert_eq!(issued.issued_by, Some(w.manager.user_id));

        let res = acknowledge_corrective_action(
            &w.store,
            &w.worker_actor,
            a.id,
            ack("Ada Lovelace"),
            client(),
        );
        // The worker's legal name is "Ana Lee", so the typed name must not match.
        assert!(matches!(res.await, Err(Error::Validation(_))));
        let res = acknowledge_corrective_action(
            &w.store,
            &w.worker_actor,
            a.id,
            AcknowledgeCorrectiveAction {
                comment: Some("I want to add context.".into()),
                ..ack("Ana Lee")
            },
            client(),
        )
        .await
        .unwrap();
        assert_eq!(res.action.status, CorrectiveStatus::Acknowledged);
        assert!(res.note.contains("does not mean you agree"));
        let sig_id = res.action.signature_id.expect("signature recorded");
        let sig = crate::signatures::get_signature(&w.store, &w.owner, sig_id)
            .await
            .unwrap();
        assert_eq!(sig.subject_type, "corrective_action");
        assert_eq!(sig.subject_id, a.id);

        let closed = close_corrective_action(
            &w.store,
            &w.manager,
            a.id,
            CloseCorrectiveAction { outcome: None },
        )
        .await
        .unwrap();
        assert_eq!(closed.status, CorrectiveStatus::Closed);

        let log = audit_list(
            &w.store,
            &w.owner,
            &AuditQuery {
                entity_id: Some(a.id),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let actions: Vec<_> = log.iter().map(|l| l.action.as_str()).collect();
        assert!(actions.contains(&"issue"));
        assert!(actions.contains(&"acknowledge"));
        assert!(actions.contains(&"close"));
    }

    #[tokio::test]
    async fn issue_notifies_the_worker_and_emits_an_event() {
        let w = world().await;
        let a = create_corrective_action(&w.store, &w.manager, w.worker_id, written("Late"))
            .await
            .unwrap();
        issue_corrective_action(&w.store, &w.manager, a.id)
            .await
            .unwrap();
        let mine = list_notifications(
            &w.store,
            &w.worker_actor,
            false,
            hrms_core::notifications::Page::new(Some(100), Some(0)),
        )
        .await
        .unwrap();
        assert!(
            mine.iter()
                .any(|n| n.kind == EVENT_ISSUED && n.link.as_deref() == Some("/me/corrective"))
        );
        let (events,): (i64,) = sqlx::query_as(
            "SELECT COUNT(*) FROM webhook_events WHERE organization_id = ? AND event = ?",
        )
        .bind(w.owner.organization_id)
        .bind(EVENT_ISSUED)
        .fetch_one(&w.store.pool)
        .await
        .unwrap();
        assert_eq!(events, 1);
    }

    #[tokio::test]
    async fn contractors_are_refused() {
        let w = world().await;
        let e = employer(&w.store, &w.owner).await;
        let contractor = worker(&w.store, &w.owner, e, WorkerType::Contractor).await;
        let r = create_corrective_action(&w.store, &w.manager, contractor, written("Late")).await;
        assert!(is_validation(&r));
    }

    #[tokio::test]
    async fn pip_dates_are_checked_on_create_and_update() {
        let w = world().await;
        assert!(is_validation(
            &create_corrective_action(
                &w.store,
                &w.manager,
                w.worker_id,
                pip((2026, 1, 1), (2026, 1, 1))
            )
            .await
        ));
        assert!(is_validation(
            &create_corrective_action(
                &w.store,
                &w.manager,
                w.worker_id,
                pip((2026, 1, 1), (2026, 9, 1))
            )
            .await
        ));
        let mut warning = written("Late");
        warning.pip_start = NaiveDate::from_ymd_opt(2026, 1, 1);
        assert!(is_validation(
            &create_corrective_action(&w.store, &w.manager, w.worker_id, warning).await
        ));

        let a = create_corrective_action(
            &w.store,
            &w.manager,
            w.worker_id,
            pip((2026, 1, 1), (2026, 3, 1)),
        )
        .await
        .unwrap();
        // Changing the level to a warning requires clearing the PIP dates.
        let bad = UpdateCorrectiveAction {
            level: Some(CorrectiveLevel::FinalWarning),
            ..Default::default()
        };
        assert!(matches!(
            update_corrective_action(&w.store, &w.manager, a.id, bad).await,
            Err(Error::Validation(_))
        ));
        let good = UpdateCorrectiveAction {
            level: Some(CorrectiveLevel::FinalWarning),
            pip_start: Some(None),
            pip_end: Some(None),
            ..Default::default()
        };
        let updated = update_corrective_action(&w.store, &w.manager, a.id, good)
            .await
            .unwrap();
        assert_eq!(updated.level, CorrectiveLevel::FinalWarning);
        assert_eq!(updated.pip_start, None);
    }

    #[tokio::test]
    async fn draft_is_invisible_to_the_worker() {
        let w = world().await;
        let a = create_corrective_action(&w.store, &w.manager, w.worker_id, written("Late"))
            .await
            .unwrap();
        assert!(matches!(
            get_corrective_action(&w.store, &w.worker_actor, a.id).await,
            Err(Error::NotFound(_))
        ));
        assert!(
            list_corrective_actions(&w.store, &w.worker_actor, w.worker_id)
                .await
                .unwrap()
                .is_empty()
        );
        assert!(
            my_corrective_actions(&w.store, &w.worker_actor)
                .await
                .unwrap()
                .is_empty()
        );
        issue_corrective_action(&w.store, &w.manager, a.id)
            .await
            .unwrap();
        assert_eq!(
            my_corrective_actions(&w.store, &w.worker_actor)
                .await
                .unwrap()
                .len(),
            1
        );
    }

    #[tokio::test]
    async fn readers_are_hr_owner_and_the_issuing_manager() {
        let w = world().await;
        let other_manager = actor_for(
            &w.store,
            &w.owner,
            &[AccessRole::Manager],
            None,
            ActorType::User,
        )
        .await;
        let a = create_corrective_action(&w.store, &w.manager, w.worker_id, written("Late"))
            .await
            .unwrap();
        assert!(get_corrective_action(&w.store, &w.hr, a.id).await.is_ok());
        assert!(
            get_corrective_action(&w.store, &w.manager, a.id)
                .await
                .is_ok()
        );
        assert!(matches!(
            get_corrective_action(&w.store, &other_manager, a.id).await,
            Err(Error::NotFound(_))
        ));
        let accountant = actor_for(
            &w.store,
            &w.owner,
            &[AccessRole::Accountant],
            None,
            ActorType::User,
        )
        .await;
        assert!(matches!(
            get_corrective_action(&w.store, &accountant, a.id).await,
            Err(Error::Forbidden(_))
        ));
        assert!(matches!(
            list_corrective_actions(&w.store, &accountant, w.worker_id).await,
            Err(Error::Forbidden(_))
        ));
    }

    #[tokio::test]
    async fn acknowledging_twice_is_a_conflict_and_drafts_cannot_be_acknowledged() {
        let w = world().await;
        let a = create_corrective_action(&w.store, &w.manager, w.worker_id, written("Late"))
            .await
            .unwrap();
        assert!(matches!(
            acknowledge_corrective_action(
                &w.store,
                &w.worker_actor,
                a.id,
                ack("Ana Lee"),
                client()
            )
            .await,
            Err(Error::NotFound(_))
        ));
        issue_corrective_action(&w.store, &w.manager, a.id)
            .await
            .unwrap();
        acknowledge_corrective_action(&w.store, &w.worker_actor, a.id, ack("Ana Lee"), client())
            .await
            .unwrap();
        assert!(matches!(
            acknowledge_corrective_action(
                &w.store,
                &w.worker_actor,
                a.id,
                ack("Ana Lee"),
                client()
            )
            .await,
            Err(Error::Conflict(_))
        ));
    }

    #[tokio::test]
    async fn agents_and_other_workers_cannot_acknowledge() {
        let w = world().await;
        let a = create_corrective_action(&w.store, &w.manager, w.worker_id, written("Late"))
            .await
            .unwrap();
        issue_corrective_action(&w.store, &w.manager, a.id)
            .await
            .unwrap();
        let bot = actor_for(
            &w.store,
            &w.owner,
            &[AccessRole::Employee],
            None,
            ActorType::Agent,
        )
        .await;
        assert!(matches!(
            acknowledge_corrective_action(&w.store, &bot, a.id, ack("Ana Lee"), client()).await,
            Err(Error::Forbidden(_))
        ));
        let other_worker_id = {
            let e = employer(&w.store, &w.owner).await;
            worker(&w.store, &w.owner, e, WorkerType::Employee).await
        };
        let other = actor_for(
            &w.store,
            &w.owner,
            &[AccessRole::Employee],
            Some(other_worker_id),
            ActorType::User,
        )
        .await;
        assert!(matches!(
            acknowledge_corrective_action(&w.store, &other, a.id, ack("Ana Lee"), client()).await,
            Err(Error::NotFound(_))
        ));
    }

    #[tokio::test]
    async fn close_rules_for_pips_and_states() {
        let w = world().await;
        let a = create_corrective_action(
            &w.store,
            &w.manager,
            w.worker_id,
            pip((2026, 1, 1), (2026, 3, 1)),
        )
        .await
        .unwrap();
        // Draft cannot be closed.
        assert!(matches!(
            close_corrective_action(
                &w.store,
                &w.manager,
                a.id,
                CloseCorrectiveAction {
                    outcome: Some(PipOutcome::Successful)
                }
            )
            .await,
            Err(Error::Conflict(_))
        ));
        issue_corrective_action(&w.store, &w.manager, a.id)
            .await
            .unwrap();
        assert!(matches!(
            close_corrective_action(
                &w.store,
                &w.manager,
                a.id,
                CloseCorrectiveAction { outcome: None }
            )
            .await,
            Err(Error::Validation(_))
        ));
        let closed = close_corrective_action(
            &w.store,
            &w.manager,
            a.id,
            CloseCorrectiveAction {
                outcome: Some(PipOutcome::Extended),
            },
        )
        .await
        .unwrap();
        assert_eq!(closed.outcome, Some(PipOutcome::Extended));
        assert!(matches!(
            close_corrective_action(
                &w.store,
                &w.manager,
                a.id,
                CloseCorrectiveAction { outcome: None }
            )
            .await,
            Err(Error::Conflict(_))
        ));

        let warning = create_corrective_action(&w.store, &w.manager, w.worker_id, written("Late"))
            .await
            .unwrap();
        issue_corrective_action(&w.store, &w.manager, warning.id)
            .await
            .unwrap();
        assert!(matches!(
            close_corrective_action(
                &w.store,
                &w.manager,
                warning.id,
                CloseCorrectiveAction {
                    outcome: Some(PipOutcome::Successful)
                }
            )
            .await,
            Err(Error::Validation(_))
        ));
    }

    #[tokio::test]
    async fn permissions_and_other_organizations() {
        let w = world().await;
        let worker_actor = w.worker_actor.clone();
        assert!(matches!(
            create_corrective_action(&w.store, &worker_actor, w.worker_id, written("Late")).await,
            Err(Error::Forbidden(_))
        ));
        let accountant = actor_for(
            &w.store,
            &w.owner,
            &[AccessRole::Accountant],
            None,
            ActorType::User,
        )
        .await;
        assert!(matches!(
            create_corrective_action(&w.store, &accountant, w.worker_id, written("Late")).await,
            Err(Error::Forbidden(_))
        ));
        let a = create_corrective_action(&w.store, &w.manager, w.worker_id, written("Late"))
            .await
            .unwrap();
        let other = Actor {
            organization_id: new_id(),
            ..w.hr.clone()
        };
        assert!(matches!(
            get_corrective_action(&w.store, &other, a.id).await,
            Err(Error::NotFound(_))
        ));
        assert!(matches!(
            issue_corrective_action(&w.store, &other, a.id).await,
            Err(Error::NotFound(_))
        ));
        assert!(
            list_corrective_actions(&w.store, &w.hr, w.worker_id)
                .await
                .unwrap()
                .len()
                == 1
        );
    }

    #[tokio::test]
    async fn only_drafts_are_edited_and_text_is_bounded() {
        let w = world().await;
        let a = create_corrective_action(&w.store, &w.manager, w.worker_id, written("Late"))
            .await
            .unwrap();
        let too_long = UpdateCorrectiveAction {
            summary: Some("s".repeat(501)),
            ..Default::default()
        };
        assert!(matches!(
            update_corrective_action(&w.store, &w.manager, a.id, too_long).await,
            Err(Error::Validation(_))
        ));
        issue_corrective_action(&w.store, &w.manager, a.id)
            .await
            .unwrap();
        let edit = UpdateCorrectiveAction {
            summary: Some("Changed".into()),
            ..Default::default()
        };
        assert!(matches!(
            update_corrective_action(&w.store, &w.manager, a.id, edit).await,
            Err(Error::Conflict(_))
        ));
    }
}
