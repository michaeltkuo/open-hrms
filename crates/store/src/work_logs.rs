//! Contractor work logs (WP-308, TIME-11). Submitted by the contractor (a person, for themself) or by a
//! `TimeManage` holder; approved or rejected by `TimeManage`. Paid by contractor payments via `mark_paid_in_tx`.
use chrono::{DateTime, NaiveDate, Utc};
use hrms_core::auth::{Actor, Permission};
use hrms_core::ids::new_id;
use hrms_core::money::Cents;
use hrms_core::time::Minutes;
use hrms_core::work_logs::*;
use hrms_core::workers::WorkerType;
use hrms_core::{Error, FieldError, Result};
use serde_json::json;
use sqlx::sqlite::SqliteConnection;
use uuid::Uuid;

use crate::Store;
use crate::audit;
use crate::db::{Tx, db_err, now};
use crate::notifications::notify_permission_holders;
use crate::webhooks::emit;

const LOG: &str = "work_log";

#[derive(sqlx::FromRow)]
struct LogRow {
    id: Uuid,
    organization_id: Uuid,
    worker_id: Uuid,
    work_date: NaiveDate,
    role_id: Option<Uuid>,
    shift_id: Option<Uuid>,
    event_id: Option<Uuid>,
    description: String,
    quantity: Option<i64>,
    minutes: Option<i64>,
    amount_cents: Option<i64>,
    status: String,
    submitted_by: Uuid,
    decided_by: Option<Uuid>,
    decided_at: Option<DateTime<Utc>>,
    decision_note: Option<String>,
    payment_id: Option<Uuid>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl LogRow {
    fn into_log(self) -> Result<WorkLog> {
        let status = WorkLogStatus::parse(&self.status).ok_or_else(|| {
            Error::internal(format!("work_logs.status has bad value {:?}", self.status))
        })?;
        Ok(WorkLog {
            id: self.id,
            organization_id: self.organization_id,
            worker_id: self.worker_id,
            work_date: self.work_date,
            role_id: self.role_id,
            shift_id: self.shift_id,
            event_id: self.event_id,
            description: self.description,
            quantity: self.quantity,
            minutes: self.minutes.map(Minutes),
            amount: self.amount_cents.map(Cents),
            status,
            submitted_by: self.submitted_by,
            decided_by: self.decided_by,
            decided_at: self.decided_at,
            decision_note: self.decision_note,
            payment_id: self.payment_id,
            created_at: self.created_at,
            updated_at: self.updated_at,
        })
    }
}

const COLS: &str = "id, organization_id, worker_id, work_date, role_id, shift_id, event_id, description, quantity, minutes, amount_cents, status, submitted_by, decided_by, decided_at, decision_note, payment_id, created_at, updated_at";

async fn load(conn: &mut SqliteConnection, org: Uuid, id: Uuid) -> Result<WorkLog> {
    sqlx::query_as::<_, LogRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {COLS} FROM work_logs WHERE organization_id = ? AND id = ?"
    )))
    .bind(org)
    .bind(id)
    .fetch_optional(conn)
    .await
    .map_err(db_err)?
    .ok_or(Error::NotFound(LOG))?
    .into_log()
}

/// Submitting and editing: the contractor themself (a person) or a `TimeManage` holder.
fn require_self_or_manager(actor: &Actor, worker_id: Uuid) -> Result<()> {
    if actor.is_self(worker_id) && actor.is_human() {
        return Ok(());
    }
    actor.require(Permission::TimeManage)
}

/// The worker must exist in this organization and be a contractor (employees never have work logs).
async fn require_contractor(tx: &mut Tx, org: Uuid, worker_id: Uuid) -> Result<()> {
    let row: Option<(String,)> =
        sqlx::query_as("SELECT worker_type FROM workers WHERE organization_id = ? AND id = ?")
            .bind(org)
            .bind(worker_id)
            .fetch_optional(&mut **tx)
            .await
            .map_err(db_err)?;
    match row {
        None => Err(field_error("worker_id", "does not exist")),
        Some((t,)) if t == WorkerType::Contractor.as_str() => Ok(()),
        Some(_) => Err(field_error("worker_id", "must be a contractor")),
    }
}

/// The role, when given, must exist in this organization.
async fn require_role(tx: &mut Tx, org: Uuid, role_id: Option<Uuid>) -> Result<()> {
    let Some(role_id) = role_id else {
        return Ok(());
    };
    let found: Option<(i64,)> =
        sqlx::query_as("SELECT 1 FROM job_roles WHERE organization_id = ? AND id = ?")
            .bind(org)
            .bind(role_id)
            .fetch_optional(&mut **tx)
            .await
            .map_err(db_err)?;
    found
        .map(|_| ())
        .ok_or_else(|| field_error("role_id", "does not exist"))
}

fn field_error(field: &str, message: &str) -> Error {
    Error::Validation(vec![FieldError::new(field, message)])
}

fn clean_note(note: Option<String>) -> Option<String> {
    note.map(|n| n.trim().to_string()).filter(|n| !n.is_empty())
}

/// Submits a work log (status `submitted`). Allowed: the contractor themself (a person), or `TimeManage`.
/// Emits `work_log.submitted` and notifies `TimeManage` holders.
pub async fn submit_work_log(store: &Store, actor: &Actor, input: NewWorkLog) -> Result<WorkLog> {
    require_self_or_manager(actor, input.worker_id)?;
    let today = now().date_naive();
    validate_new_work_log(&input, today)?;
    let t = now();
    let log = WorkLog {
        id: new_id(),
        organization_id: actor.organization_id,
        worker_id: input.worker_id,
        work_date: input.work_date,
        role_id: input.role_id,
        shift_id: input.shift_id,
        event_id: input.event_id,
        description: input.description.trim().to_string(),
        quantity: input.quantity,
        minutes: input.minutes,
        amount: input.amount,
        status: WorkLogStatus::Submitted,
        submitted_by: actor.user_id,
        decided_by: None,
        decided_at: None,
        decision_note: None,
        payment_id: None,
        created_at: t,
        updated_at: t,
    };
    let mut tx = store.begin().await?;
    require_contractor(&mut tx, actor.organization_id, log.worker_id).await?;
    require_role(&mut tx, actor.organization_id, log.role_id).await?;
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "INSERT INTO work_logs ({COLS}) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"
    )))
    .bind(log.id)
    .bind(log.organization_id)
    .bind(log.worker_id)
    .bind(log.work_date)
    .bind(log.role_id)
    .bind(log.shift_id)
    .bind(log.event_id)
    .bind(&log.description)
    .bind(log.quantity)
    .bind(log.minutes.map(|m| m.0))
    .bind(log.amount.map(|a| a.0))
    .bind(log.status.as_str())
    .bind(log.submitted_by)
    .bind(log.decided_by)
    .bind(log.decided_at)
    .bind(&log.decision_note)
    .bind(log.payment_id)
    .bind(log.created_at)
    .bind(log.updated_at)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    audit::record(
        &mut tx,
        actor,
        "create",
        LOG,
        log.id,
        None::<&()>,
        Some(&log),
    )
    .await?;
    emit(
        &mut tx,
        actor.organization_id,
        "work_log.submitted",
        json!({ "id": log.id, "worker_id": log.worker_id, "work_date": log.work_date }),
    )
    .await?;
    notify_permission_holders(
        &mut tx,
        actor.organization_id,
        Permission::TimeManage,
        LOG,
        "Work log submitted",
        "A contractor submitted a work log for review.",
        None,
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(log)
}

/// Reads one work log. Allowed: `TimeRead`, or the worker the log belongs to (self).
pub async fn get_work_log(store: &Store, actor: &Actor, id: Uuid) -> Result<WorkLog> {
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    let log = load(&mut conn, actor.organization_id, id).await?;
    if !actor.is_self(log.worker_id) {
        actor.require(Permission::TimeRead)?;
    }
    Ok(log)
}

/// Lists work logs, newest work date first. With `TimeRead` the filter applies as given. Without it, the
/// caller sees only their own logs: a filter for another worker is refused, and a caller with no linked
/// worker gets an empty list.
pub async fn list_work_logs(
    store: &Store,
    actor: &Actor,
    filter: &WorkLogFilter,
) -> Result<Vec<WorkLog>> {
    let worker_id = if actor.has(Permission::TimeRead) {
        filter.worker_id
    } else {
        if filter.worker_id.is_some_and(|w| !actor.is_self(w)) {
            return Err(Error::Forbidden(Permission::TimeRead.as_str().into()));
        }
        match actor.worker_id {
            Some(w) => Some(w),
            None => return Ok(vec![]),
        }
    };
    let status = filter.status.map(WorkLogStatus::as_str);
    let rows = sqlx::query_as::<_, LogRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {COLS} FROM work_logs
         WHERE organization_id = ?
           AND (? IS NULL OR worker_id = ?)
           AND (? IS NULL OR status = ?)
           AND (? IS NULL OR work_date >= ?)
           AND (? IS NULL OR work_date <= ?)
         ORDER BY work_date DESC, created_at DESC, id DESC"
    )))
    .bind(actor.organization_id)
    .bind(worker_id)
    .bind(worker_id)
    .bind(status)
    .bind(status)
    .bind(filter.from)
    .bind(filter.from)
    .bind(filter.to)
    .bind(filter.to)
    .fetch_all(&store.pool)
    .await
    .map_err(db_err)?;
    rows.into_iter().map(LogRow::into_log).collect()
}

/// The signed-in worker's own work logs (`GET /me/work-logs`). Empty when no worker is linked.
pub async fn list_my_work_logs(
    store: &Store,
    actor: &Actor,
    filter: &WorkLogFilter,
) -> Result<Vec<WorkLog>> {
    let Some(worker_id) = actor.worker_id else {
        return Ok(vec![]);
    };
    let own = WorkLogFilter {
        worker_id: Some(worker_id),
        ..filter.clone()
    };
    list_work_logs(store, actor, &own).await
}

/// Edits a work log. Only while it is `submitted`; otherwise Conflict. Same actors as submit.
pub async fn update_work_log(
    store: &Store,
    actor: &Actor,
    id: Uuid,
    input: UpdateWorkLog,
) -> Result<WorkLog> {
    let before = get_work_log(store, actor, id).await?;
    require_self_or_manager(actor, before.worker_id)?;
    if before.status != WorkLogStatus::Submitted {
        return Err(Error::Conflict(format!(
            "work log is {}; only submitted work logs can be changed",
            before.status.as_str()
        )));
    }
    let mut after = before.clone();
    if let Some(d) = input.work_date {
        after.work_date = d;
    }
    if let Some(r) = input.role_id {
        after.role_id = r;
    }
    if let Some(s) = input.shift_id {
        after.shift_id = s;
    }
    if let Some(e) = input.event_id {
        after.event_id = e;
    }
    if let Some(d) = input.description {
        after.description = d.trim().to_string();
    }
    if let Some(q) = input.quantity {
        after.quantity = q;
    }
    if let Some(m) = input.minutes {
        after.minutes = m;
    }
    if let Some(a) = input.amount {
        after.amount = a;
    }
    validate_work_log_values(
        &after.description,
        after.work_date,
        after.quantity,
        after.minutes,
        after.amount,
        now().date_naive(),
    )?;
    after.updated_at = now();
    let mut tx = store.begin().await?;
    if after.role_id != before.role_id {
        require_role(&mut tx, actor.organization_id, after.role_id).await?;
    }
    let res = sqlx::query(
        "UPDATE work_logs SET work_date = ?, role_id = ?, shift_id = ?, event_id = ?, description = ?,
         quantity = ?, minutes = ?, amount_cents = ?, updated_at = ?
         WHERE organization_id = ? AND id = ? AND status = 'submitted'",
    )
    .bind(after.work_date)
    .bind(after.role_id)
    .bind(after.shift_id)
    .bind(after.event_id)
    .bind(&after.description)
    .bind(after.quantity)
    .bind(after.minutes.map(|m| m.0))
    .bind(after.amount.map(|a| a.0))
    .bind(after.updated_at)
    .bind(actor.organization_id)
    .bind(id)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    if res.rows_affected() != 1 {
        return Err(Error::Conflict(
            "work log was decided while you were editing it".into(),
        ));
    }
    audit::record(
        &mut tx,
        actor,
        "update",
        LOG,
        id,
        Some(&before),
        Some(&after),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(after)
}

/// Approves a submitted work log (`TimeManage`). Emits `work_log.approved`.
pub async fn approve_work_log(
    store: &Store,
    actor: &Actor,
    id: Uuid,
    input: WorkLogDecision,
) -> Result<WorkLog> {
    decide(store, actor, id, WorkLogStatus::Approved, input).await
}

/// Rejects a submitted work log (`TimeManage`). The note is required.
pub async fn reject_work_log(
    store: &Store,
    actor: &Actor,
    id: Uuid,
    input: WorkLogDecision,
) -> Result<WorkLog> {
    decide(store, actor, id, WorkLogStatus::Rejected, input).await
}

async fn decide(
    store: &Store,
    actor: &Actor,
    id: Uuid,
    to: WorkLogStatus,
    input: WorkLogDecision,
) -> Result<WorkLog> {
    actor.require(Permission::TimeManage)?;
    let note = clean_note(input.note);
    validate_decision(note.as_deref(), to == WorkLogStatus::Rejected)?;
    let before = {
        let mut conn = store.pool.acquire().await.map_err(db_err)?;
        load(&mut conn, actor.organization_id, id).await?
    };
    if before.status != WorkLogStatus::Submitted {
        return Err(Error::Conflict(format!(
            "work log is {}; only submitted work logs can be decided",
            before.status.as_str()
        )));
    }
    let t = now();
    let mut after = before.clone();
    after.status = to;
    after.decided_by = Some(actor.user_id);
    after.decided_at = Some(t);
    after.decision_note = note;
    after.updated_at = t;
    let mut tx = store.begin().await?;
    let res = sqlx::query(
        "UPDATE work_logs SET status = ?, decided_by = ?, decided_at = ?, decision_note = ?, updated_at = ?
         WHERE organization_id = ? AND id = ? AND status = 'submitted'",
    )
    .bind(after.status.as_str())
    .bind(after.decided_by)
    .bind(after.decided_at)
    .bind(&after.decision_note)
    .bind(after.updated_at)
    .bind(actor.organization_id)
    .bind(id)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    if res.rows_affected() != 1 {
        return Err(Error::Conflict(
            "work log was decided while you were deciding it".into(),
        ));
    }
    let action = if to == WorkLogStatus::Approved {
        "approve"
    } else {
        "reject"
    };
    audit::record(&mut tx, actor, action, LOG, id, Some(&before), Some(&after)).await?;
    if to == WorkLogStatus::Approved {
        emit(
            &mut tx,
            actor.organization_id,
            "work_log.approved",
            json!({ "id": id, "worker_id": after.worker_id, "work_date": after.work_date }),
        )
        .await?;
    }
    tx.commit().await.map_err(db_err)?;
    Ok(after)
}

/// Marks approved work logs as paid by a contractor payment (WP-407), inside the caller's transaction.
/// Any id that is not `approved` in this organization fails the whole transaction with Conflict.
/// Duplicate ids are paid once. The caller audits the payment itself.
pub async fn mark_paid_in_tx(
    tx: &mut Tx,
    organization_id: Uuid,
    ids: &[Uuid],
    payment_id: Uuid,
) -> Result<()> {
    let mut ids = ids.to_vec();
    ids.sort();
    ids.dedup();
    let t = now();
    for id in ids {
        let res = sqlx::query(
            "UPDATE work_logs SET status = 'paid', payment_id = ?, updated_at = ?
             WHERE organization_id = ? AND id = ? AND status = 'approved'",
        )
        .bind(payment_id)
        .bind(t)
        .bind(organization_id)
        .bind(id)
        .execute(&mut **tx)
        .await
        .map_err(db_err)?;
        if res.rows_affected() != 1 {
            return Err(Error::Conflict(format!("work log {id} is not approved")));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audit::{AuditQuery, list as audit_list};
    use crate::testing::{actor_with, setup};
    use crate::users::{NewUser, authenticate, create_token, create_user};
    use hrms_core::auth::{AccessRole, ActorType};
    use hrms_core::money::Cents;
    use hrms_core::organization::{Address, NewLegalEmployer};
    use hrms_core::workers::{ContractorEntity, FlsaStatus, NewWorker, WorkerStatus, WorkerType};

    fn addr() -> Address {
        Address {
            line1: "1 Main St".into(),
            line2: None,
            city: "Orlando".into(),
            state: "FL".into(),
            postal_code: "32801".into(),
        }
    }

    async fn employer(store: &Store, owner: &Actor) -> Uuid {
        crate::organization::create_legal_employer(
            store,
            owner,
            NewLegalEmployer {
                name: "Studio LLC".into(),
                ein: Some("12-3456789".into()),
                address: addr(),
            },
        )
        .await
        .unwrap()
        .id
    }

    /// A worker of the given type. Contractors are created without FLSA status, as 1099 workers.
    async fn worker(store: &Store, owner: &Actor, emp: Uuid, t: WorkerType) -> Uuid {
        let contractor = t == WorkerType::Contractor;
        crate::workers::create_worker(
            store,
            owner,
            NewWorker {
                legal_first_name: "Ada".into(),
                legal_middle_name: None,
                legal_last_name: "Lovelace".into(),
                preferred_name: None,
                email: None,
                phone: None,
                address: None,
                custom_fields: Default::default(),
                worker_type: t,
                status: WorkerStatus::Candidate,
                legal_employer_id: emp,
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

    /// A user linked to `worker_id` with the given access roles.
    async fn worker_actor(
        store: &Store,
        owner: &Actor,
        worker_id: Uuid,
        roles: &[AccessRole],
    ) -> Actor {
        let u = create_user(
            store,
            owner,
            NewUser {
                email: format!("{}@test.dev", new_id()),
                display_name: "Worker".into(),
                password: None,
                roles: roles.to_vec(),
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

    fn past() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 11, 20).unwrap()
    }

    fn log(worker_id: Uuid) -> NewWorkLog {
        NewWorkLog {
            worker_id,
            work_date: past(),
            role_id: None,
            shift_id: None,
            event_id: None,
            description: "Mural install".into(),
            quantity: None,
            minutes: Some(Minutes(240)),
            amount: None,
        }
    }

    fn filter() -> WorkLogFilter {
        WorkLogFilter::default()
    }

    fn fields(r: Result<WorkLog>) -> Vec<String> {
        match r {
            Err(Error::Validation(errs)) => errs.into_iter().map(|e| e.field).collect(),
            other => panic!("expected validation error, got {other:?}"),
        }
    }

    async fn webhook_count(store: &Store, event: &str) -> i64 {
        sqlx::query_scalar("SELECT COUNT(*) FROM webhook_events WHERE event = ?")
            .bind(event)
            .fetch_one(&store.pool)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn employee_cannot_have_work_logs() {
        let (store, owner) = setup().await;
        let e = employer(&store, &owner).await;
        let emp = worker(&store, &owner, e, WorkerType::Employee).await;
        assert_eq!(
            fields(submit_work_log(&store, &owner, log(emp)).await),
            vec!["worker_id"]
        );
    }

    #[tokio::test]
    async fn unknown_worker_and_role_are_validation_errors() {
        let (store, owner) = setup().await;
        assert_eq!(
            fields(submit_work_log(&store, &owner, log(new_id())).await),
            vec!["worker_id"]
        );
        let e = employer(&store, &owner).await;
        let c = worker(&store, &owner, e, WorkerType::Contractor).await;
        let with_role = NewWorkLog {
            role_id: Some(new_id()),
            ..log(c)
        };
        assert_eq!(
            fields(submit_work_log(&store, &owner, with_role).await),
            vec!["role_id"]
        );
    }

    #[tokio::test]
    async fn future_date_and_empty_measure_rejected() {
        let (store, owner) = setup().await;
        let e = employer(&store, &owner).await;
        let c = worker(&store, &owner, e, WorkerType::Contractor).await;
        let future = NewWorkLog {
            work_date: NaiveDate::from_ymd_opt(2999, 1, 1).unwrap(),
            ..log(c)
        };
        assert_eq!(
            fields(submit_work_log(&store, &owner, future).await),
            vec!["work_date"]
        );
        let nothing = NewWorkLog {
            minutes: None,
            ..log(c)
        };
        assert_eq!(
            fields(submit_work_log(&store, &owner, nothing).await),
            vec!["_"]
        );
    }

    #[tokio::test]
    async fn contractor_submits_manager_approves_with_events_and_audit() {
        let (store, owner) = setup().await;
        let e = employer(&store, &owner).await;
        let c = worker(&store, &owner, e, WorkerType::Contractor).await;
        let contractor = worker_actor(&store, &owner, c, &[AccessRole::Contractor]).await;

        let submitted = submit_work_log(&store, &contractor, log(c)).await.unwrap();
        assert_eq!(submitted.status, WorkLogStatus::Submitted);
        assert_eq!(submitted.minutes, Some(Minutes(240)));
        assert_eq!(webhook_count(&store, "work_log.submitted").await, 1);

        // The owner holds TimeManage, so the submission notifies them in-app.
        let notes: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM notifications WHERE user_id = ? AND kind = 'work_log'",
        )
        .bind(owner.user_id)
        .fetch_one(&store.pool)
        .await
        .unwrap();
        assert_eq!(notes, 1);

        let approved = approve_work_log(&store, &owner, submitted.id, WorkLogDecision::default())
            .await
            .unwrap();
        assert_eq!(approved.status, WorkLogStatus::Approved);
        assert_eq!(approved.decided_by, Some(owner.user_id));
        assert!(approved.decided_at.is_some());
        assert_eq!(webhook_count(&store, "work_log.approved").await, 1);

        let log_entries = audit_list(
            &store,
            &owner,
            &AuditQuery {
                entity_id: Some(submitted.id),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(
            log_entries
                .iter()
                .map(|l| l.action.as_str())
                .collect::<Vec<_>>(),
            ["approve", "create"]
        );
    }

    #[tokio::test]
    async fn submit_is_limited_to_self_or_time_manage() {
        let (store, owner) = setup().await;
        let e = employer(&store, &owner).await;
        let c1 = worker(&store, &owner, e, WorkerType::Contractor).await;
        let c2 = worker(&store, &owner, e, WorkerType::Contractor).await;
        let contractor1 = worker_actor(&store, &owner, c1, &[AccessRole::Contractor]).await;
        assert!(matches!(
            submit_work_log(&store, &contractor1, log(c2)).await,
            Err(Error::Forbidden(_))
        ));
        // A manager holds TimeManage and may submit for any contractor.
        let manager = actor_with(&store, &owner, &[AccessRole::Manager]).await;
        assert!(submit_work_log(&store, &manager, log(c2)).await.is_ok());
        // An agent acting for the worker is not the worker in person, so it is refused.
        let agent = Actor {
            actor_type: ActorType::Agent,
            roles: vec![AccessRole::Contractor],
            ..contractor1.clone()
        };
        assert!(matches!(
            submit_work_log(&store, &agent, log(c1)).await,
            Err(Error::Forbidden(_))
        ));
    }

    #[tokio::test]
    async fn reject_needs_a_note_and_decided_logs_cannot_change() {
        let (store, owner) = setup().await;
        let e = employer(&store, &owner).await;
        let c = worker(&store, &owner, e, WorkerType::Contractor).await;
        let contractor = worker_actor(&store, &owner, c, &[AccessRole::Contractor]).await;
        let w = submit_work_log(&store, &contractor, log(c)).await.unwrap();

        let no_note = reject_work_log(
            &store,
            &owner,
            w.id,
            WorkLogDecision {
                note: Some("  ".into()),
            },
        )
        .await;
        assert_eq!(fields(no_note), vec!["note"]);

        let rejected = reject_work_log(
            &store,
            &owner,
            w.id,
            WorkLogDecision {
                note: Some("Hours do not match the call sheet".into()),
            },
        )
        .await
        .unwrap();
        assert_eq!(rejected.status, WorkLogStatus::Rejected);
        assert_eq!(
            rejected.decision_note.as_deref(),
            Some("Hours do not match the call sheet")
        );
        assert_eq!(webhook_count(&store, "work_log.approved").await, 0);

        // Rejected logs cannot be edited or decided again.
        let edit = update_work_log(
            &store,
            &contractor,
            w.id,
            UpdateWorkLog {
                minutes: Some(Some(Minutes(60))),
                ..Default::default()
            },
        )
        .await;
        assert!(matches!(edit, Err(Error::Conflict(_))));
        assert!(matches!(
            approve_work_log(&store, &owner, w.id, WorkLogDecision::default()).await,
            Err(Error::Conflict(_))
        ));
    }

    #[tokio::test]
    async fn edit_while_submitted_then_conflict_after_approval() {
        let (store, owner) = setup().await;
        let e = employer(&store, &owner).await;
        let c = worker(&store, &owner, e, WorkerType::Contractor).await;
        let contractor = worker_actor(&store, &owner, c, &[AccessRole::Contractor]).await;
        let w = submit_work_log(&store, &contractor, log(c)).await.unwrap();

        let edited = update_work_log(
            &store,
            &contractor,
            w.id,
            UpdateWorkLog {
                minutes: Some(None),
                amount: Some(Some(Cents(15_000))),
                description: Some("  Mural install, two walls  ".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(edited.minutes, None);
        assert_eq!(edited.amount, Some(Cents(15_000)));
        assert_eq!(edited.description, "Mural install, two walls");

        // Clearing every measure fails validation and changes nothing.
        let cleared = update_work_log(
            &store,
            &contractor,
            w.id,
            UpdateWorkLog {
                amount: Some(None),
                ..Default::default()
            },
        )
        .await;
        assert_eq!(fields(cleared), vec!["_"]);

        approve_work_log(&store, &owner, w.id, WorkLogDecision::default())
            .await
            .unwrap();
        let late = update_work_log(
            &store,
            &owner,
            w.id,
            UpdateWorkLog {
                amount: Some(Some(Cents(1))),
                ..Default::default()
            },
        )
        .await;
        assert!(matches!(late, Err(Error::Conflict(_))));
    }

    #[tokio::test]
    async fn self_sees_own_only() {
        let (store, owner) = setup().await;
        let e = employer(&store, &owner).await;
        let c1 = worker(&store, &owner, e, WorkerType::Contractor).await;
        let c2 = worker(&store, &owner, e, WorkerType::Contractor).await;
        let a1 = worker_actor(&store, &owner, c1, &[AccessRole::Contractor]).await;
        let a2 = worker_actor(&store, &owner, c2, &[AccessRole::Contractor]).await;
        let mine = submit_work_log(&store, &a1, log(c1)).await.unwrap();
        let theirs = submit_work_log(&store, &a2, log(c2)).await.unwrap();

        assert_eq!(get_work_log(&store, &a1, mine.id).await.unwrap(), mine);
        assert!(matches!(
            get_work_log(&store, &a1, theirs.id).await,
            Err(Error::Forbidden(_))
        ));
        let all = list_work_logs(&store, &a1, &filter()).await.unwrap();
        assert_eq!(all, vec![mine.clone()]);
        assert!(matches!(
            list_work_logs(
                &store,
                &a1,
                &WorkLogFilter {
                    worker_id: Some(c2),
                    ..filter()
                }
            )
            .await,
            Err(Error::Forbidden(_))
        ));
        assert_eq!(
            list_my_work_logs(&store, &a2, &filter()).await.unwrap(),
            vec![theirs]
        );
        // A user with no linked worker sees nothing.
        let nobody = actor_with(&store, &owner, &[AccessRole::Contractor]).await;
        assert!(
            list_my_work_logs(&store, &nobody, &filter())
                .await
                .unwrap()
                .is_empty()
        );
        assert!(
            list_work_logs(&store, &nobody, &filter())
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn list_filters_by_status_and_dates() {
        let (store, owner) = setup().await;
        let e = employer(&store, &owner).await;
        let c = worker(&store, &owner, e, WorkerType::Contractor).await;
        let early = submit_work_log(
            &store,
            &owner,
            NewWorkLog {
                work_date: NaiveDate::from_ymd_opt(2026, 11, 1).unwrap(),
                ..log(c)
            },
        )
        .await
        .unwrap();
        let late = submit_work_log(&store, &owner, log(c)).await.unwrap();
        approve_work_log(&store, &owner, late.id, WorkLogDecision::default())
            .await
            .unwrap();

        let approved = list_work_logs(
            &store,
            &owner,
            &WorkLogFilter {
                worker_id: Some(c),
                status: Some(WorkLogStatus::Approved),
                ..filter()
            },
        )
        .await
        .unwrap();
        assert_eq!(approved.len(), 1);
        assert_eq!(approved[0].id, late.id);

        let november = list_work_logs(
            &store,
            &owner,
            &WorkLogFilter {
                from: Some(NaiveDate::from_ymd_opt(2026, 11, 1).unwrap()),
                to: Some(NaiveDate::from_ymd_opt(2026, 11, 10).unwrap()),
                ..filter()
            },
        )
        .await
        .unwrap();
        assert_eq!(
            november.iter().map(|l| l.id).collect::<Vec<_>>(),
            vec![early.id]
        );
    }

    #[tokio::test]
    async fn permissions_for_decisions_and_reads() {
        let (store, owner) = setup().await;
        let e = employer(&store, &owner).await;
        let c = worker(&store, &owner, e, WorkerType::Contractor).await;
        let w = submit_work_log(&store, &owner, log(c)).await.unwrap();
        let accountant = actor_with(&store, &owner, &[AccessRole::Accountant]).await;
        assert!(matches!(
            approve_work_log(&store, &accountant, w.id, WorkLogDecision::default()).await,
            Err(Error::Forbidden(_))
        ));
        // Accountants hold TimeRead, so they can read every log.
        assert!(get_work_log(&store, &accountant, w.id).await.is_ok());
        let other_org = Actor {
            organization_id: new_id(),
            ..owner.clone()
        };
        assert!(matches!(
            get_work_log(&store, &other_org, w.id).await,
            Err(Error::NotFound(_))
        ));
        assert!(
            list_work_logs(&store, &other_org, &filter())
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn mark_paid_in_tx_pays_approved_logs_or_nothing() {
        let (store, owner) = setup().await;
        let e = employer(&store, &owner).await;
        let c = worker(&store, &owner, e, WorkerType::Contractor).await;
        let a = submit_work_log(&store, &owner, log(c)).await.unwrap();
        let b = submit_work_log(&store, &owner, log(c)).await.unwrap();
        approve_work_log(&store, &owner, a.id, WorkLogDecision::default())
            .await
            .unwrap();
        let payment = new_id();

        // `b` is still submitted, so the whole call fails and `a` stays approved.
        let mut tx = store.begin().await.unwrap();
        let err = mark_paid_in_tx(&mut tx, owner.organization_id, &[a.id, b.id], payment).await;
        assert!(matches!(err, Err(Error::Conflict(_))));
        drop(tx);
        assert_eq!(
            get_work_log(&store, &owner, a.id).await.unwrap().status,
            WorkLogStatus::Approved
        );

        approve_work_log(&store, &owner, b.id, WorkLogDecision::default())
            .await
            .unwrap();
        let mut tx = store.begin().await.unwrap();
        mark_paid_in_tx(&mut tx, owner.organization_id, &[a.id, a.id, b.id], payment)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        for id in [a.id, b.id] {
            let paid = get_work_log(&store, &owner, id).await.unwrap();
            assert_eq!(paid.status, WorkLogStatus::Paid);
            assert_eq!(paid.payment_id, Some(payment));
        }
        // Paid logs are final.
        assert!(matches!(
            reject_work_log(
                &store,
                &owner,
                a.id,
                WorkLogDecision {
                    note: Some("late".into())
                }
            )
            .await,
            Err(Error::Conflict(_))
        ));
    }

    #[tokio::test]
    async fn role_and_shift_references_are_stored() {
        let (store, owner) = setup().await;
        let e = employer(&store, &owner).await;
        let c = worker(&store, &owner, e, WorkerType::Contractor).await;
        let shift = new_id();
        let w = submit_work_log(
            &store,
            &owner,
            NewWorkLog {
                shift_id: Some(shift),
                ..log(c)
            },
        )
        .await
        .unwrap();
        assert_eq!(w.shift_id, Some(shift));
        assert_eq!(w.role_id, None);
        assert_eq!(w.submitted_by, owner.user_id);
    }
}
