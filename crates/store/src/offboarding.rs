//! Offboarding (WP-505, OFF-1..6). Starting an offboarding requests a termination personnel action
//! (it does not approve it), releases future shifts and cancels pending future time off, then creates
//! the task checklist. Completing or waiving the last required task completes the offboarding.
//!
//! Follows the shape of `organization.rs`. Every public fn checks its permission first. Reads use a
//! pooled connection. Calls that open their own transaction (`personnel_actions::request_action`) run
//! before this module's transaction starts, so no transaction is ever nested.
use chrono::{DateTime, Days, NaiveDate, Utc};
use hrms_core::auth::{Actor, Permission};
use hrms_core::ids::new_id;
use hrms_core::offboarding::*;
use hrms_core::personnel_actions::{ActionType, NewPersonnelAction};
use hrms_core::validate::Validator;
use hrms_core::workers::{EmploymentChange, Worker, WorkerStatus};
use hrms_core::{Error, FieldError, Result};
use serde_json::json;
use sqlx::sqlite::SqliteConnection;
use uuid::Uuid;

use crate::Store;
use crate::audit;
use crate::db::{Tx, db_err, now};
use crate::organization;
use crate::personnel_actions;
use crate::scopes;
use crate::time_off_requests;
use crate::webhooks::emit;
use crate::workers;

const OFFBOARDING: &str = "offboarding";
const TASK: &str = "offboarding_task";
const ASSIGNEE_WORKER: &str = "worker";

fn bad_value(field: &str, value: &str) -> Error {
    Error::internal(format!("bad {field} in database: {value}"))
}

fn field_error(field: &str, message: &str) -> Error {
    Error::Validation(vec![FieldError::new(field, message)])
}

/// HR-side reads: `OffboardingManage`, or `PersonnelActionsRead` (managers see offboardings too).
fn require_read(actor: &Actor) -> Result<()> {
    if actor.has(Permission::OffboardingManage) || actor.has(Permission::PersonnelActionsRead) {
        Ok(())
    } else {
        actor.require(Permission::OffboardingManage)
    }
}

// ---------- rows ----------

#[derive(sqlx::FromRow)]
struct OffRow {
    id: Uuid,
    organization_id: Uuid,
    worker_id: Uuid,
    personnel_action_id: Option<Uuid>,
    separation: String,
    reason: String,
    notice_date: Option<NaiveDate>,
    last_day: NaiveDate,
    rehire_eligible: Option<bool>,
    status: String,
    created_by: Uuid,
    created_at: DateTime<Utc>,
    completed_at: Option<DateTime<Utc>>,
}

impl TryFrom<OffRow> for Offboarding {
    type Error = Error;
    fn try_from(r: OffRow) -> Result<Self> {
        Ok(Offboarding {
            id: r.id,
            organization_id: r.organization_id,
            worker_id: r.worker_id,
            personnel_action_id: r.personnel_action_id,
            separation: Separation::parse(&r.separation)
                .ok_or_else(|| bad_value("separation", &r.separation))?,
            reason: r.reason,
            notice_date: r.notice_date,
            last_day: r.last_day,
            rehire_eligible: r.rehire_eligible,
            status: OffboardingStatus::parse(&r.status)
                .ok_or_else(|| bad_value("status", &r.status))?,
            created_by: r.created_by,
            created_at: r.created_at,
            completed_at: r.completed_at,
        })
    }
}

const OFF_COLS: &str = "id, organization_id, worker_id, personnel_action_id, separation, reason, notice_date, last_day, rehire_eligible, status, created_by, created_at, completed_at";

#[derive(sqlx::FromRow)]
struct TaskRow {
    id: Uuid,
    offboarding_id: Uuid,
    key: String,
    title: String,
    assignee: String,
    due_on: Option<NaiveDate>,
    status: String,
    note: Option<String>,
    completed_by: Option<Uuid>,
    completed_at: Option<DateTime<Utc>>,
    position: i64,
}

impl TryFrom<TaskRow> for OffboardingTask {
    type Error = Error;
    fn try_from(r: TaskRow) -> Result<Self> {
        Ok(OffboardingTask {
            id: r.id,
            offboarding_id: r.offboarding_id,
            key: r.key,
            title: r.title,
            assignee: r.assignee,
            due_on: r.due_on,
            status: TaskStatus::parse(&r.status).ok_or_else(|| bad_value("status", &r.status))?,
            note: r.note,
            completed_by: r.completed_by,
            completed_at: r.completed_at,
            position: r.position,
        })
    }
}

const TASK_COLS: &str = "id, offboarding_id, key, title, assignee, due_on, status, note, completed_by, completed_at, position";

// ---------- connection-level reads and writes ----------

async fn load_offboarding(conn: &mut SqliteConnection, org: Uuid, id: Uuid) -> Result<Offboarding> {
    sqlx::query_as::<_, OffRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {OFF_COLS} FROM offboardings WHERE organization_id = ? AND id = ?"
    )))
    .bind(org)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)?
    .ok_or(Error::NotFound(OFFBOARDING))?
    .try_into()
}

async fn load_tasks(
    conn: &mut SqliteConnection,
    org: Uuid,
    offboarding_id: Uuid,
) -> Result<Vec<OffboardingTask>> {
    let rows = sqlx::query_as::<_, TaskRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {TASK_COLS} FROM offboarding_tasks WHERE organization_id = ? AND offboarding_id = ? ORDER BY position"
    )))
    .bind(org)
    .bind(offboarding_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;
    rows.into_iter().map(TryInto::try_into).collect()
}

async fn load_task(conn: &mut SqliteConnection, org: Uuid, id: Uuid) -> Result<OffboardingTask> {
    sqlx::query_as::<_, TaskRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {TASK_COLS} FROM offboarding_tasks WHERE organization_id = ? AND id = ?"
    )))
    .bind(org)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)?
    .ok_or(Error::NotFound(TASK))?
    .try_into()
}

/// True when the worker already has an open offboarding in this organization.
async fn open_exists(conn: &mut SqliteConnection, org: Uuid, worker_id: Uuid) -> Result<bool> {
    let (count,): (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM offboardings WHERE organization_id = ? AND worker_id = ? AND status = 'open'",
    )
    .bind(org)
    .bind(worker_id)
    .fetch_one(&mut *conn)
    .await
    .map_err(db_err)?;
    Ok(count > 0)
}

async fn insert_offboarding(conn: &mut SqliteConnection, o: &Offboarding) -> Result<()> {
    sqlx::query(
        "INSERT INTO offboardings (id, organization_id, worker_id, personnel_action_id, separation, reason, notice_date,
         last_day, rehire_eligible, status, created_by, created_at, completed_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(o.id)
    .bind(o.organization_id)
    .bind(o.worker_id)
    .bind(o.personnel_action_id)
    .bind(o.separation.as_str())
    .bind(&o.reason)
    .bind(o.notice_date)
    .bind(o.last_day)
    .bind(o.rehire_eligible)
    .bind(o.status.as_str())
    .bind(o.created_by)
    .bind(o.created_at)
    .bind(o.completed_at)
    .execute(&mut *conn)
    .await
    .map_err(db_err)?;
    Ok(())
}

async fn insert_task(conn: &mut SqliteConnection, org: Uuid, t: &OffboardingTask) -> Result<()> {
    sqlx::query(
        "INSERT INTO offboarding_tasks (id, organization_id, offboarding_id, key, title, assignee, due_on, status,
         note, completed_by, completed_at, position)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(t.id)
    .bind(org)
    .bind(t.offboarding_id)
    .bind(&t.key)
    .bind(&t.title)
    .bind(&t.assignee)
    .bind(t.due_on)
    .bind(t.status.as_str())
    .bind(&t.note)
    .bind(t.completed_by)
    .bind(t.completed_at)
    .bind(t.position)
    .execute(&mut *conn)
    .await
    .map_err(db_err)?;
    Ok(())
}

/// True when the error is SQLite's "no such table" (the table belongs to a work package not merged yet).
fn is_missing_table(e: &sqlx::Error) -> bool {
    match e {
        sqlx::Error::Database(d) => d.message().contains("no such table"),
        _ => false,
    }
}

/// Start of the day after `last_day`, UTC. Shifts starting at or after it are after the last day.
fn after_last_day(last_day: NaiveDate) -> DateTime<Utc> {
    last_day
        .checked_add_days(Days::new(1))
        .unwrap_or(last_day)
        .and_hms_opt(0, 0, 0)
        .unwrap_or_default()
        .and_utc()
}

/// Drops the worker's assignments to shifts that start after the last day (WP-302 tables).
/// Ignored when the shift tables do not exist yet.
async fn release_future_shifts(
    conn: &mut SqliteConnection,
    org: Uuid,
    worker_id: Uuid,
    last_day: NaiveDate,
) -> Result<()> {
    let res = sqlx::query(
        "UPDATE shift_assignments SET status = 'dropped'
         WHERE organization_id = ? AND worker_id = ? AND status IN ('assigned', 'offered')
           AND shift_id IN (SELECT id FROM shifts WHERE organization_id = ? AND starts_at > ?)",
    )
    .bind(org)
    .bind(worker_id)
    .bind(org)
    .bind(after_last_day(last_day))
    .execute(&mut *conn)
    .await;
    match res {
        Ok(_) => Ok(()),
        Err(e) if is_missing_table(&e) => Ok(()),
        Err(e) => Err(db_err(e)),
    }
}

/// Cancels the worker's pending time-off requests that run past the last day (WP-402 table).
/// Approved requests are already in the ledger and need a review, so they are left alone.
/// Ignored when the table does not exist yet.
async fn cancel_future_time_off(
    conn: &mut SqliteConnection,
    org: Uuid,
    worker_id: Uuid,
    last_day: NaiveDate,
) -> Result<()> {
    let res = sqlx::query(
        "UPDATE time_off_requests SET status = 'cancelled'
         WHERE organization_id = ? AND worker_id = ? AND status = 'pending' AND end_date > ?",
    )
    .bind(org)
    .bind(worker_id)
    .bind(last_day)
    .execute(&mut *conn)
    .await;
    match res {
        Ok(_) => Ok(()),
        Err(e) if is_missing_table(&e) => Ok(()),
        Err(e) => Err(db_err(e)),
    }
}

/// The state the worker's rules apply to: the home location's state, else the legal employer's.
async fn worker_state(store: &Store, actor: &Actor, w: &Worker) -> Result<String> {
    if let Some(loc) = w.home_location_id {
        match organization::get_work_location(store, actor, loc).await {
            Ok(l) => return Ok(l.address.state),
            Err(Error::NotFound(_)) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(
        organization::get_legal_employer(store, actor, w.legal_employer_id)
            .await?
            .address
            .state,
    )
}

/// Checks that an existing action to link is a termination for this worker.
async fn check_linked_action(
    store: &Store,
    actor: &Actor,
    worker_id: Uuid,
    action_id: Uuid,
) -> Result<Uuid> {
    let action = personnel_actions::get_action(store, actor, action_id)
        .await
        .map_err(|e| match e {
            Error::NotFound(_) => field_error("personnel_action_id", "does not exist"),
            other => other,
        })?;
    if action.worker_id != worker_id || action.action_type != ActionType::Termination {
        return Err(field_error(
            "personnel_action_id",
            "must be a termination action for this worker",
        ));
    }
    Ok(action.id)
}

/// Loads the offboardings (optionally filtered by worker) with their tasks, in one pass.
async fn details_for(
    conn: &mut SqliteConnection,
    org: Uuid,
    offboardings: Vec<Offboarding>,
) -> Result<Vec<OffboardingDetail>> {
    let mut out = Vec::with_capacity(offboardings.len());
    for offboarding in offboardings {
        let tasks = load_tasks(conn, org, offboarding.id).await?;
        out.push(OffboardingDetail { offboarding, tasks });
    }
    Ok(out)
}

async fn offboardings_where_worker(
    conn: &mut SqliteConnection,
    org: Uuid,
    worker_id: Uuid,
) -> Result<Vec<Offboarding>> {
    let rows = sqlx::query_as::<_, OffRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {OFF_COLS} FROM offboardings WHERE organization_id = ? AND worker_id = ? ORDER BY created_at"
    )))
    .bind(org)
    .bind(worker_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;
    rows.into_iter().map(TryInto::try_into).collect()
}

// ---------- public services ----------

/// Starts an offboarding for a worker (OFF-1). Needs `OffboardingManage`.
///
/// Unless `personnel_action_id` is given, requests a termination action effective `last_day` (it stays
/// pending until someone with `PersonnelActionsApprove` approves it). Then, in one transaction: releases
/// future shifts, cancels pending future time off, writes the default task list and emits
/// `offboarding.started`. Returns `Conflict` when the worker already has an open offboarding.
pub async fn start_offboarding(
    store: &Store,
    actor: &Actor,
    worker_id: Uuid,
    input: NewOffboarding,
) -> Result<OffboardingDetail> {
    actor.require(Permission::OffboardingManage)?;
    validate_new_offboarding(&input)?;
    let org = actor.organization_id;
    let worker = workers::get_worker(store, actor, worker_id).await?;
    {
        let mut conn = store.pool.acquire().await.map_err(db_err)?;
        if open_exists(&mut conn, org, worker_id).await? {
            return Err(Error::Conflict(
                "worker already has an open offboarding".into(),
            ));
        }
    }
    let reason = input.reason.clone().unwrap_or_default();
    let state = worker_state(store, actor, &worker).await?;

    // Outside any transaction of ours: request_action opens its own.
    let action_id = match input.personnel_action_id {
        Some(id) => check_linked_action(store, actor, worker_id, id).await?,
        None => {
            let change = EmploymentChange {
                status: Some(WorkerStatus::Terminated),
                end_date: Some(Some(input.last_day)),
                ..Default::default()
            };
            personnel_actions::request_action(
                store,
                actor,
                NewPersonnelAction {
                    worker_id,
                    action_type: ActionType::Termination,
                    effective_date: input.last_day,
                    reason_code: input.separation.reason_code().into(),
                    notes: Some(reason.clone()),
                    change,
                },
            )
            .await?
            .id
        }
    };

    let offboarding = Offboarding {
        id: new_id(),
        organization_id: org,
        worker_id,
        personnel_action_id: Some(action_id),
        separation: input.separation,
        reason,
        notice_date: input.notice_date,
        last_day: input.last_day,
        rehire_eligible: input.rehire_eligible,
        status: OffboardingStatus::Open,
        created_by: actor.user_id,
        created_at: now(),
        completed_at: None,
    };
    let tasks: Vec<OffboardingTask> = default_tasks(worker.worker_type, &state, input.last_day)
        .into_iter()
        .enumerate()
        .map(|(i, (key, title, assignee, due))| OffboardingTask {
            id: new_id(),
            offboarding_id: offboarding.id,
            key: key.into(),
            title,
            assignee: assignee.into(),
            due_on: due,
            status: TaskStatus::Open,
            note: default_note(key).map(String::from),
            completed_by: None,
            completed_at: None,
            position: i as i64,
        })
        .collect();
    let detail = OffboardingDetail {
        offboarding: offboarding.clone(),
        tasks: tasks.clone(),
    };

    let mut tx: Tx = store.begin().await?;
    if open_exists(&mut tx, org, worker_id).await? {
        return Err(Error::Conflict(
            "worker already has an open offboarding".into(),
        ));
    }
    release_future_shifts(&mut tx, org, worker_id, input.last_day).await?;
    cancel_future_time_off(&mut tx, org, worker_id, input.last_day).await?;
    time_off_requests::cancel_approved_after_in_tx(&mut tx, actor, worker_id, input.last_day)
        .await?;
    insert_offboarding(&mut tx, &offboarding).await?;
    for t in &tasks {
        insert_task(&mut tx, org, t).await?;
    }
    audit::record(
        &mut tx,
        actor,
        "create",
        OFFBOARDING,
        offboarding.id,
        None::<&()>,
        Some(&offboarding),
    )
    .await?;
    emit(
        &mut tx,
        org,
        "offboarding.started",
        json!({
            "offboarding_id": offboarding.id,
            "worker_id": worker_id,
            "last_day": input.last_day.to_string(),
        }),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(detail)
}

/// Cancels an open offboarding (OFF-6). Needs `OffboardingManage`, and only a person may do it.
/// Sets the offboarding cancelled and waives its open tasks with `reason`; each waived task is audited.
/// Released shifts are not restored. Refused with `Conflict` unless the offboarding is open.
///
/// The linked termination personnel action is left as it is: personnel actions have no cancel helper
/// that runs inside another transaction, and the offboarding does not own that action's status.
pub async fn cancel_offboarding(
    store: &Store,
    actor: &Actor,
    id: Uuid,
    reason: String,
) -> Result<OffboardingDetail> {
    actor.require(Permission::OffboardingManage)?;
    if !actor.is_human() {
        return Err(Error::Forbidden(
            "only a person can cancel an offboarding".into(),
        ));
    }
    let mut v = Validator::new();
    v.required("reason", &reason, 1000);
    v.finish()?;
    let reason = reason.trim().to_string();
    let org = actor.organization_id;
    {
        let mut conn = store.pool.acquire().await.map_err(db_err)?;
        let off = load_offboarding(&mut conn, org, id).await?;
        scopes::require_in_scope(&mut conn, actor, off.worker_id).await?;
    }

    let t = now();
    let mut tx: Tx = store.begin().await?;
    let before = load_offboarding(&mut tx, org, id).await?;
    if before.status != OffboardingStatus::Open {
        return Err(Error::Conflict(format!(
            "offboarding is {}, cannot be cancelled",
            before.status.as_str()
        )));
    }
    let after = Offboarding {
        status: OffboardingStatus::Cancelled,
        ..before.clone()
    };
    sqlx::query(
        "UPDATE offboardings SET status = 'cancelled' WHERE organization_id = ? AND id = ?",
    )
    .bind(org)
    .bind(id)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    audit::record(
        &mut tx,
        actor,
        "cancel",
        OFFBOARDING,
        id,
        Some(&before),
        Some(&after),
    )
    .await?;
    // The termination it requested is called off too, unless it has already taken effect.
    if let Some(action_id) = before.personnel_action_id {
        personnel_actions::cancel_unapplied_in_tx(&mut tx, actor, action_id).await?;
    }
    let open_tasks = load_tasks(&mut tx, org, id).await?;
    for task in open_tasks
        .into_iter()
        .filter(|task| task.status == TaskStatus::Open)
    {
        let before_task = task.clone();
        let after_task = OffboardingTask {
            status: TaskStatus::Waived,
            note: Some(reason.clone()),
            completed_by: Some(actor.user_id),
            completed_at: Some(t),
            ..task
        };
        sqlx::query(
            "UPDATE offboarding_tasks SET status = ?, note = ?, completed_by = ?, completed_at = ?
             WHERE organization_id = ? AND id = ?",
        )
        .bind(after_task.status.as_str())
        .bind(&after_task.note)
        .bind(after_task.completed_by)
        .bind(after_task.completed_at)
        .bind(org)
        .bind(after_task.id)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
        audit::record(
            &mut tx,
            actor,
            "update",
            TASK,
            after_task.id,
            Some(&before_task),
            Some(&after_task),
        )
        .await?;
    }
    tx.commit().await.map_err(db_err)?;

    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    let tasks = load_tasks(&mut conn, org, id).await?;
    Ok(OffboardingDetail {
        offboarding: after,
        tasks,
    })
}

/// All offboardings of one worker, with every task (HR view). Needs `OffboardingManage` or `PersonnelActionsRead`.
/// Workers see their own worker-assigned tasks through `my_offboardings` instead.
pub async fn get_worker_offboardings(
    store: &Store,
    actor: &Actor,
    worker_id: Uuid,
) -> Result<Vec<OffboardingDetail>> {
    require_read(actor)?;
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    scopes::require_in_scope(&mut conn, actor, worker_id).await?;
    let list = offboardings_where_worker(&mut conn, actor.organization_id, worker_id).await?;
    details_for(&mut conn, actor.organization_id, list).await
}

/// Offboardings in the organization, optionally filtered by status, newest last day first.
/// Needs `OffboardingManage` or `PersonnelActionsRead`.
pub async fn list_offboardings(
    store: &Store,
    actor: &Actor,
    status: Option<OffboardingStatus>,
) -> Result<Vec<Offboarding>> {
    require_read(actor)?;
    let scope = {
        let mut conn = store.pool.acquire().await.map_err(db_err)?;
        scopes::with_self(scopes::worker_scope(&mut conn, actor).await?, actor)
    };
    let (scope_sql, scope_ids) = scopes::scope_clause("worker_id", &scope);
    let mut query = sqlx::query_as::<_, OffRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {OFF_COLS} FROM offboardings WHERE organization_id = ? AND (? IS NULL OR status = ?){scope_sql}
         ORDER BY last_day DESC, created_at DESC"
    )))
    .bind(actor.organization_id)
    .bind(status.map(|s| s.as_str()))
    .bind(status.map(|s| s.as_str()));
    for id in &scope_ids {
        query = query.bind(*id);
    }
    let rows = query.fetch_all(&store.pool).await.map_err(db_err)?;
    rows.into_iter().map(TryInto::try_into).collect()
}

/// The signed-in worker's own offboardings, showing only tasks assigned to the worker. Returns an
/// empty list for a user not linked to a worker. Works for any signed-in user (self-service).
pub async fn my_offboardings(store: &Store, actor: &Actor) -> Result<Vec<WorkerOffboarding>> {
    let Some(worker_id) = actor.worker_id else {
        return Ok(Vec::new());
    };
    let org = actor.organization_id;
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    let list = offboardings_where_worker(&mut conn, org, worker_id).await?;
    let mut out = Vec::with_capacity(list.len());
    for o in list {
        let tasks = load_tasks(&mut conn, org, o.id)
            .await?
            .into_iter()
            .filter(|t| t.assignee == ASSIGNEE_WORKER)
            .collect();
        out.push(WorkerOffboarding {
            id: o.id,
            last_day: o.last_day,
            status: o.status,
            completed_at: o.completed_at,
            tasks,
        });
    }
    Ok(out)
}

/// May the actor change this task? Managers (`OffboardingManage`) may change any task. The worker may
/// complete their own worker-assigned tasks; anyone else gets `Forbidden`.
fn authorize_task(
    actor: &Actor,
    off: &Offboarding,
    task: &OffboardingTask,
    manager_only: bool,
) -> Result<()> {
    if actor.has(Permission::OffboardingManage) {
        return Ok(());
    }
    if !manager_only && actor.is_self(off.worker_id) && task.assignee == ASSIGNEE_WORKER {
        return Ok(());
    }
    actor.require(Permission::OffboardingManage)
}

/// Marks an open task done (OFF-2). Managers, or the worker for their own worker-assigned task.
/// Completing the last open required task completes the offboarding and emits `offboarding.completed`.
/// Optional tasks can still be finished after the offboarding is complete.
pub async fn complete_task(store: &Store, actor: &Actor, task_id: Uuid) -> Result<OffboardingTask> {
    set_task_status(store, actor, task_id, TaskStatus::Done, None, false).await
}

/// Waives an open task with a required note (OFF-2). Managers only. Waived tasks count as finished.
pub async fn waive_task(
    store: &Store,
    actor: &Actor,
    task_id: Uuid,
    input: WaiveTask,
) -> Result<OffboardingTask> {
    actor.require(Permission::OffboardingManage)?;
    validate_waive_task(&input)?;
    set_task_status(
        store,
        actor,
        task_id,
        TaskStatus::Waived,
        Some(input.note),
        true,
    )
    .await
}

async fn set_task_status(
    store: &Store,
    actor: &Actor,
    task_id: Uuid,
    status: TaskStatus,
    note: Option<String>,
    manager_only: bool,
) -> Result<OffboardingTask> {
    let org = actor.organization_id;
    // Phase 1: read and check on a pooled connection (no transaction held).
    let (task, off) = {
        let mut conn = store.pool.acquire().await.map_err(db_err)?;
        let task = load_task(&mut conn, org, task_id).await?;
        let off = load_offboarding(&mut conn, org, task.offboarding_id).await?;
        scopes::require_in_scope(&mut conn, actor, off.worker_id).await?;
        (task, off)
    };
    authorize_task(actor, &off, &task, manager_only)?;
    if off.status == OffboardingStatus::Cancelled {
        return Err(Error::Conflict("offboarding is cancelled".into()));
    }

    // Phase 2: one transaction for the task, the optional completion of the offboarding, and audit.
    let t = now();
    let mut tx: Tx = store.begin().await?;
    let before = load_task(&mut tx, org, task_id).await?;
    if before.status != TaskStatus::Open {
        return Err(Error::Conflict("task is already finished".into()));
    }
    let after = OffboardingTask {
        status,
        note: note.or(before.note.clone()),
        completed_by: Some(actor.user_id),
        completed_at: Some(t),
        ..before.clone()
    };
    sqlx::query(
        "UPDATE offboarding_tasks SET status = ?, note = ?, completed_by = ?, completed_at = ?
         WHERE organization_id = ? AND id = ?",
    )
    .bind(after.status.as_str())
    .bind(&after.note)
    .bind(after.completed_by)
    .bind(after.completed_at)
    .bind(org)
    .bind(task_id)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    audit::record(
        &mut tx,
        actor,
        "update",
        TASK,
        task_id,
        Some(&before),
        Some(&after),
    )
    .await?;

    let current = load_offboarding(&mut tx, org, off.id).await?;
    if current.status == OffboardingStatus::Open {
        let tasks = load_tasks(&mut tx, org, off.id).await?;
        let all_required_finished = tasks
            .iter()
            .filter(|t| is_required_key(&t.key))
            .all(|t| t.status != TaskStatus::Open);
        if all_required_finished {
            sqlx::query(
                "UPDATE offboardings SET status = 'complete', completed_at = ? WHERE organization_id = ? AND id = ?",
            )
            .bind(t)
            .bind(org)
            .bind(off.id)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
            let completed = Offboarding {
                status: OffboardingStatus::Complete,
                completed_at: Some(t),
                ..current.clone()
            };
            audit::record(
                &mut tx,
                actor,
                "complete",
                OFFBOARDING,
                off.id,
                Some(&current),
                Some(&completed),
            )
            .await?;
            emit(
                &mut tx,
                org,
                "offboarding.completed",
                json!({
                    "offboarding_id": off.id,
                    "worker_id": off.worker_id,
                    "completed_at": t,
                }),
            )
            .await?;
        }
    }
    tx.commit().await.map_err(db_err)?;
    Ok(after)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{actor_with, setup};
    use crate::users::{NewUser, authenticate, create_token, create_user};
    use hrms_core::auth::AccessRole;
    use hrms_core::organization::{Address, NewLegalEmployer, NewWorkLocation};
    use hrms_core::roles::{NewJobRole, WorkerEligibility};
    use hrms_core::workers::{ContractorEntity, FlsaStatus, NewWorker, WorkerType};

    fn addr(state: &str) -> Address {
        Address {
            line1: "1 Main St".into(),
            line2: None,
            city: "Somewhere".into(),
            state: state.into(),
            postal_code: "32801".into(),
        }
    }

    fn d(s: &str) -> NaiveDate {
        s.parse().unwrap()
    }

    /// A legal employer in `state`, with a worker of `worker_type` set to active. Returns the worker id.
    async fn active_worker(
        store: &Store,
        owner: &Actor,
        state: &str,
        worker_type: WorkerType,
    ) -> Uuid {
        let employer = organization::create_legal_employer(
            store,
            owner,
            NewLegalEmployer {
                name: format!("Studio {}", new_id()),
                ein: None,
                address: addr(state),
            },
        )
        .await
        .unwrap();
        let w = workers::create_worker(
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
                worker_type,
                status: WorkerStatus::Candidate,
                legal_employer_id: employer.id,
                home_location_id: None,
                department_id: None,
                manager_id: None,
                flsa_status: (worker_type == WorkerType::Employee).then_some(FlsaStatus::NonExempt),
                contractor_entity: (worker_type == WorkerType::Contractor)
                    .then_some(ContractorEntity::Individual),
                business_name: None,
                start_date: None,
                end_date: None,
            },
        )
        .await
        .unwrap();
        sqlx::query("UPDATE workers SET status = 'active' WHERE id = ?")
            .bind(w.id)
            .execute(&store.pool)
            .await
            .unwrap();
        w.id
    }

    fn start_input(last_day: &str) -> NewOffboarding {
        NewOffboarding {
            separation: Separation::Voluntary,
            reason: Some("Relocating".into()),
            notice_date: Some(d("2026-02-20")),
            last_day: d(last_day),
            rehire_eligible: Some(true),
            personnel_action_id: None,
        }
    }

    /// A user linked to `worker_id` with the given roles.
    async fn worker_user(store: &Store, owner: &Actor, worker_id: Uuid) -> Actor {
        let u = create_user(
            store,
            owner,
            NewUser {
                email: format!("{}@test.dev", new_id()),
                display_name: "Worker".into(),
                password: None,
                roles: vec![AccessRole::Employee],
                worker_id: Some(worker_id),
            },
        )
        .await
        .unwrap();
        let t = create_token(store, owner, u.id, "test", hrms_core::auth::ActorType::User)
            .await
            .unwrap();
        authenticate(store, &t).await.unwrap()
    }

    #[tokio::test]
    async fn start_creates_pending_termination_and_task_list() {
        let (store, owner) = setup().await;
        let w = active_worker(&store, &owner, "FL", WorkerType::Employee).await;
        let detail = start_offboarding(&store, &owner, w, start_input("2026-03-10"))
            .await
            .unwrap();
        assert_eq!(detail.offboarding.status, OffboardingStatus::Open);
        assert_eq!(
            detail.tasks.len(),
            6,
            "FL employee has no separation notice"
        );

        let action = personnel_actions::get_action(
            &store,
            &owner,
            detail.offboarding.personnel_action_id.unwrap(),
        )
        .await
        .unwrap();
        assert_eq!(action.action_type, ActionType::Termination);
        assert_eq!(action.status.as_str(), "pending");
        assert_eq!(action.effective_date, d("2026-03-10"));
        assert_eq!(action.change.status, Some(WorkerStatus::Terminated));

        // Reading back gives the same detail.
        let got = get_worker_offboardings(&store, &owner, w).await.unwrap();
        assert_eq!(got, vec![detail]);
    }

    #[tokio::test]
    async fn second_start_is_a_conflict() {
        let (store, owner) = setup().await;
        let w = active_worker(&store, &owner, "FL", WorkerType::Employee).await;
        start_offboarding(&store, &owner, w, start_input("2026-03-10"))
            .await
            .unwrap();
        let err = start_offboarding(&store, &owner, w, start_input("2026-03-10"))
            .await
            .unwrap_err();
        assert!(matches!(err, Error::Conflict(_)), "{err:?}");
    }

    #[tokio::test]
    async fn validation_and_permission_and_cross_org() {
        let (store, owner) = setup().await;
        let w = active_worker(&store, &owner, "FL", WorkerType::Employee).await;

        let mut bad = start_input("2026-03-10");
        bad.reason = None;
        assert!(matches!(
            start_offboarding(&store, &owner, w, bad).await,
            Err(Error::Validation(_))
        ));

        let mut late_notice = start_input("2026-03-10");
        late_notice.notice_date = Some(d("2026-03-11"));
        assert!(matches!(
            start_offboarding(&store, &owner, w, late_notice).await,
            Err(Error::Validation(_))
        ));

        let manager = actor_with(&store, &owner, &[AccessRole::Manager]).await;
        // Scoped to the worker's employer, so reads of this worker pass the scope check.
        let employer = crate::workers::get_worker(&store, &owner, w)
            .await
            .unwrap()
            .legal_employer_id;
        crate::scopes::add_user_scope(
            &store,
            &owner,
            manager.user_id,
            hrms_core::scopes::NewUserScope {
                kind: hrms_core::scopes::ScopeKind::LegalEmployer,
                ref_id: employer,
            },
        )
        .await
        .unwrap();
        assert!(matches!(
            start_offboarding(&store, &manager, w, start_input("2026-03-10")).await,
            Err(Error::Forbidden(_))
        ));
        // Managers may read (PersonnelActionsRead) but not start.
        start_offboarding(&store, &owner, w, start_input("2026-03-10"))
            .await
            .unwrap();
        assert_eq!(
            list_offboardings(&store, &manager, Some(OffboardingStatus::Open))
                .await
                .unwrap()
                .len(),
            1
        );

        let other = Actor {
            organization_id: new_id(),
            ..owner.clone()
        };
        assert!(matches!(
            get_worker_offboardings(&store, &other, w).await,
            Ok(list) if list.is_empty()
        ));
        assert!(
            list_offboardings(&store, &other, None)
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn georgia_employee_gets_dol_800_and_contractor_gets_its_own_list() {
        let (store, owner) = setup().await;
        let ga = active_worker(&store, &owner, "GA", WorkerType::Employee).await;
        let detail = start_offboarding(&store, &owner, ga, start_input("2026-03-10"))
            .await
            .unwrap();
        let notice = detail
            .tasks
            .iter()
            .find(|t| t.key == "separation_notice")
            .expect("GA employee has the DOL-800 task");
        assert_eq!(notice.title, "Georgia separation notice (DOL-800)");
        assert_eq!(notice.due_on, Some(d("2026-03-13")));
        assert_eq!(notice.assignee, "employer");

        let c = active_worker(&store, &owner, "GA", WorkerType::Contractor).await;
        let detail = start_offboarding(&store, &owner, c, start_input("2026-03-10"))
            .await
            .unwrap();
        let keys: Vec<&str> = detail.tasks.iter().map(|t| t.key.as_str()).collect();
        assert_eq!(
            keys,
            [
                "agreement_end",
                "final_payment",
                "materials_return",
                "access_removal"
            ]
        );
        assert_eq!(detail.tasks[1].due_on, Some(d("2026-04-09")));
    }

    #[tokio::test]
    async fn complete_all_required_tasks_completes_offboarding() {
        let (store, owner) = setup().await;
        let w = active_worker(&store, &owner, "FL", WorkerType::Employee).await;
        let detail = start_offboarding(&store, &owner, w, start_input("2026-03-10"))
            .await
            .unwrap();
        let worker = worker_user(&store, &owner, w).await;

        let mut seen_complete = false;
        for task in &detail.tasks {
            if !is_required_key(&task.key) {
                continue;
            }
            // Managers' tasks and employer tasks are done by HR; the worker's own task by the worker.
            let actor = if task.assignee == "worker" {
                &worker
            } else {
                &owner
            };
            let done = complete_task(&store, actor, task.id).await.unwrap();
            assert_eq!(done.status, TaskStatus::Done);
            assert_eq!(done.completed_by, Some(actor.user_id));
            seen_complete = true;
        }
        assert!(seen_complete);

        let got = list_offboardings(&store, &owner, Some(OffboardingStatus::Complete))
            .await
            .unwrap();
        assert_eq!(got.len(), 1);
        assert!(got[0].completed_at.is_some());

        // Optional exit interview can still be finished after completion.
        let exit = detail
            .tasks
            .iter()
            .find(|t| t.key == "exit_interview")
            .unwrap();
        let waived = waive_task(
            &store,
            &owner,
            exit.id,
            WaiveTask {
                note: "Declined".into(),
            },
        )
        .await
        .unwrap();
        assert_eq!(waived.status, TaskStatus::Waived);
        assert_eq!(waived.note.as_deref(), Some("Declined"));
        // Finishing a task twice is a conflict.
        assert!(matches!(
            complete_task(&store, &owner, exit.id).await,
            Err(Error::Conflict(_))
        ));
    }

    #[tokio::test]
    async fn worker_sees_only_worker_tasks_and_completes_only_those() {
        let (store, owner) = setup().await;
        let w = active_worker(&store, &owner, "FL", WorkerType::Employee).await;
        let detail = start_offboarding(&store, &owner, w, start_input("2026-03-10"))
            .await
            .unwrap();
        let worker = worker_user(&store, &owner, w).await;

        let mine = my_offboardings(&store, &worker).await.unwrap();
        assert_eq!(mine.len(), 1);
        assert!(!mine[0].tasks.is_empty());
        assert!(mine[0].tasks.iter().all(|t| t.assignee == "worker"));
        assert_eq!(mine[0].last_day, d("2026-03-10"));

        // Someone else's task is forbidden, the worker's own is allowed.
        let manager_task = detail
            .tasks
            .iter()
            .find(|t| t.assignee == "manager")
            .unwrap();
        assert!(matches!(
            complete_task(&store, &worker, manager_task.id).await,
            Err(Error::Forbidden(_))
        ));
        let own = detail
            .tasks
            .iter()
            .find(|t| t.assignee == "worker")
            .unwrap();
        complete_task(&store, &worker, own.id).await.unwrap();

        // The worker cannot waive, and cannot see HR lists.
        assert!(matches!(
            waive_task(&store, &worker, own.id, WaiveTask { note: "x".into() }).await,
            Err(Error::Forbidden(_))
        ));
        assert!(matches!(
            list_offboardings(&store, &worker, None).await,
            Err(Error::Forbidden(_))
        ));
        assert!(matches!(
            get_worker_offboardings(&store, &worker, w).await,
            Err(Error::Forbidden(_))
        ));
        // A user not linked to any worker sees nothing.
        let nobody = actor_with(&store, &owner, &[AccessRole::Employee]).await;
        assert!(my_offboardings(&store, &nobody).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn start_cancels_approved_future_time_off_and_returns_the_hours() {
        let (store, owner) = setup().await;
        let w = active_worker(&store, &owner, "FL", WorkerType::Employee).await;
        let org = owner.organization_id;
        let ts = "2026-01-01T00:00:00Z";
        let type_id = new_id();
        sqlx::query(
            "INSERT INTO time_off_types (id, organization_id, name, code, paid, tracks_balance, active, created_at, updated_at)
             VALUES (?, ?, 'PTO', 'pto', 1, 1, 1, ?, ?)",
        )
        .bind(type_id)
        .bind(org)
        .bind(ts)
        .bind(ts)
        .execute(&store.pool)
        .await
        .unwrap();
        // 960 minutes granted, and an approved request for two full days after the last day
        // (the usage for those days is already in the ledger).
        sqlx::query(
            "INSERT INTO time_off_ledger (id, organization_id, worker_id, type_id, date, minutes, kind, reference, note, created_by, created_at)
             VALUES (?, ?, ?, ?, '2026-01-01', 960, 'grant', NULL, NULL, ?, ?)",
        )
        .bind(new_id())
        .bind(org)
        .bind(w)
        .bind(type_id)
        .bind(owner.user_id)
        .bind(ts)
        .execute(&store.pool)
        .await
        .unwrap();
        let req = new_id();
        sqlx::query(
            "INSERT INTO time_off_requests (id, organization_id, worker_id, type_id, days, start_date, end_date,
             total_minutes, status, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, '2026-03-11', '2026-03-12', 960, 'approved', ?, ?)",
        )
        .bind(req)
        .bind(org)
        .bind(w)
        .bind(type_id)
        .bind(r#"[{"date":"2026-03-11","minutes":480},{"date":"2026-03-12","minutes":480}]"#)
        .bind(ts)
        .bind(ts)
        .execute(&store.pool)
        .await
        .unwrap();
        for day in ["2026-03-11", "2026-03-12"] {
            sqlx::query(
                "INSERT INTO time_off_ledger (id, organization_id, worker_id, type_id, date, minutes, kind, reference, note, created_by, created_at)
                 VALUES (?, ?, ?, ?, ?, -480, 'used', ?, NULL, ?, ?)",
            )
            .bind(new_id())
            .bind(org)
            .bind(w)
            .bind(type_id)
            .bind(day)
            .bind(req.to_string())
            .bind(owner.user_id)
            .bind(ts)
            .execute(&store.pool)
            .await
            .unwrap();
        }
        let balance = |store: &crate::Store| {
            let pool = store.pool.clone();
            async move {
                sqlx::query_scalar::<_, i64>(
                    "SELECT COALESCE(SUM(minutes), 0) FROM time_off_ledger WHERE organization_id = ? AND worker_id = ? AND type_id = ?",
                )
                .bind(org)
                .bind(w)
                .bind(type_id)
                .fetch_one(&pool)
                .await
                .unwrap()
            }
        };
        assert_eq!(balance(&store).await, 0);

        start_offboarding(&store, &owner, w, start_input("2026-03-10"))
            .await
            .unwrap();

        let status: String =
            sqlx::query_scalar("SELECT status FROM time_off_requests WHERE id = ?")
                .bind(req)
                .fetch_one(&store.pool)
                .await
                .unwrap();
        assert_eq!(status, "cancelled");
        // The usage came back through reversal entries, so the balance is the granted 960 again.
        assert_eq!(balance(&store).await, 960);
        let reversals: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM time_off_ledger WHERE reference = ? AND kind = 'adjustment'",
        )
        .bind(format!("request:{req}:cancel"))
        .fetch_one(&store.pool)
        .await
        .unwrap();
        assert_eq!(reversals, 2);
    }

    #[tokio::test]
    async fn cancel_waives_open_tasks_and_is_refused_when_not_open() {
        let (store, owner) = setup().await;
        let w = active_worker(&store, &owner, "FL", WorkerType::Employee).await;
        let detail = start_offboarding(&store, &owner, w, start_input("2026-03-10"))
            .await
            .unwrap();
        let id = detail.offboarding.id;
        let done = complete_task(&store, &owner, detail.tasks[0].id)
            .await
            .unwrap();

        // Only a person may cancel; a manager may not; an empty reason is refused.
        let agent = Actor {
            actor_type: hrms_core::auth::ActorType::Agent,
            ..owner.clone()
        };
        assert!(matches!(
            cancel_offboarding(&store, &agent, id, "Rescinded".into()).await,
            Err(Error::Forbidden(_))
        ));
        let manager = actor_with(&store, &owner, &[AccessRole::Manager]).await;
        assert!(matches!(
            cancel_offboarding(&store, &manager, id, "Rescinded".into()).await,
            Err(Error::Forbidden(_))
        ));
        assert!(matches!(
            cancel_offboarding(&store, &owner, id, "  ".into()).await,
            Err(Error::Validation(_))
        ));

        let cancelled = cancel_offboarding(&store, &owner, id, "  Offer rescinded ".into())
            .await
            .unwrap();
        assert_eq!(cancelled.offboarding.status, OffboardingStatus::Cancelled);
        assert_eq!(cancelled.offboarding.completed_at, None);
        let finished = cancelled.tasks.iter().find(|t| t.id == done.id).unwrap();
        assert_eq!(finished.status, TaskStatus::Done);
        let waived: Vec<_> = cancelled
            .tasks
            .iter()
            .filter(|t| t.status == TaskStatus::Waived)
            .collect();
        assert_eq!(waived.len(), detail.tasks.len() - 1);
        assert!(
            waived
                .iter()
                .all(|t| t.note.as_deref() == Some("Offer rescinded"))
        );
        assert!(cancelled.tasks.iter().all(|t| t.status != TaskStatus::Open));

        // Audited: one cancel for the offboarding, one update per waived task.
        let cancels: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM audit_log WHERE action = 'cancel' AND entity_type = 'offboarding' AND entity_id = ?",
        )
        .bind(id)
        .fetch_one(&store.pool)
        .await
        .unwrap();
        assert_eq!(cancels, 1);

        // The termination it requested is cancelled with it.
        let action_id = detail
            .offboarding
            .personnel_action_id
            .expect("starting an offboarding requests the termination");
        let status: String =
            sqlx::query_scalar("SELECT status FROM personnel_actions WHERE id = ?")
                .bind(action_id)
                .fetch_one(&store.pool)
                .await
                .unwrap();
        assert_eq!(status, "cancelled");

        // Not open any more: a second cancel is a conflict, and nothing else changes.
        assert!(matches!(
            cancel_offboarding(&store, &owner, id, "Again".into()).await,
            Err(Error::Conflict(_))
        ));
        let after = get_worker_offboardings(&store, &owner, w)
            .await
            .unwrap()
            .remove(0);
        assert_eq!(after.offboarding.status, OffboardingStatus::Cancelled);
    }

    #[tokio::test]
    async fn start_releases_future_shifts_and_cancels_pending_time_off() {
        let (store, owner) = setup().await;
        let w = active_worker(&store, &owner, "FL", WorkerType::Employee).await;
        let role = crate::roles::create_job_role(
            &store,
            &owner,
            NewJobRole {
                name: "Server".into(),
                description: None,
                default_pay_basis: hrms_core::roles::PayBasis::PerShift,
                default_rate: None,
                eligibility: WorkerEligibility::Both,
                workers_comp_code: None,
                eeo1_category: None,
                flsa_exempt_eligible: None,
            },
        )
        .await
        .unwrap();
        let employer = organization::list_legal_employers(&store, &owner)
            .await
            .unwrap()
            .remove(0);
        let loc = organization::create_work_location(
            &store,
            &owner,
            NewWorkLocation {
                legal_employer_id: employer.id,
                name: "HQ".into(),
                address: addr("FL"),
                time_zone: "America/New_York".into(),
            },
        )
        .await
        .unwrap();
        let org = owner.organization_id;
        let ts = "2026-01-01T00:00:00Z";

        // Two assignments: one shift after the last day (released), one before it (kept).
        let shift_after = new_id();
        let shift_before = new_id();
        for (id, start) in [
            (shift_after, "2026-03-20T13:00:00Z"),
            (shift_before, "2026-03-05T13:00:00Z"),
        ] {
            sqlx::query(
                "INSERT INTO shifts (id, organization_id, location_id, role_id, starts_at, ends_at, headcount,
                 fill_method, status, created_at, updated_at)
                 VALUES (?, ?, ?, ?, ?, ?, 1, 'assign', 'published', ?, ?)",
            )
            .bind(id)
            .bind(org)
            .bind(loc.id)
            .bind(role.id)
            .bind(start)
            .bind("2026-03-20T20:00:00Z")
            .bind(ts)
            .bind(ts)
            .execute(&store.pool)
            .await
            .unwrap();
            sqlx::query(
                "INSERT INTO shift_assignments (id, organization_id, shift_id, worker_id, status, assigned_by, created_at, updated_at)
                 VALUES (?, ?, ?, ?, 'assigned', ?, ?, ?)",
            )
            .bind(new_id())
            .bind(org)
            .bind(id)
            .bind(w)
            .bind(owner.user_id)
            .bind(ts)
            .bind(ts)
            .execute(&store.pool)
            .await
            .unwrap();
        }

        // Time off: a pending request that runs past the last day (cancelled), and one that ends
        // on the last day (kept).
        let type_id = new_id();
        sqlx::query(
            "INSERT INTO time_off_types (id, organization_id, name, code, paid, tracks_balance, active, created_at, updated_at)
             VALUES (?, ?, 'PTO', 'pto', 1, 1, 1, ?, ?)",
        )
        .bind(type_id)
        .bind(org)
        .bind(ts)
        .bind(ts)
        .execute(&store.pool)
        .await
        .unwrap();
        let (req_after, req_upto) = (new_id(), new_id());
        for (id, start, end) in [
            (req_after, "2026-03-11", "2026-03-14"),
            (req_upto, "2026-03-09", "2026-03-10"),
        ] {
            sqlx::query(
                "INSERT INTO time_off_requests (id, organization_id, worker_id, type_id, days, start_date, end_date,
                 total_minutes, status, created_at, updated_at)
                 VALUES (?, ?, ?, ?, '[]', ?, ?, 480, 'pending', ?, ?)",
            )
            .bind(id)
            .bind(org)
            .bind(w)
            .bind(type_id)
            .bind(start)
            .bind(end)
            .bind(ts)
            .bind(ts)
            .execute(&store.pool)
            .await
            .unwrap();
        }

        start_offboarding(&store, &owner, w, start_input("2026-03-10"))
            .await
            .unwrap();

        let status_of = |sql: &'static str, id: Uuid| {
            let pool = store.pool.clone();
            async move {
                let (s,): (String,) = sqlx::query_as(sql).bind(id).fetch_one(&pool).await.unwrap();
                s
            }
        };
        let assignment = "SELECT status FROM shift_assignments WHERE shift_id = ?";
        assert_eq!(status_of(assignment, shift_after).await, "dropped");
        assert_eq!(status_of(assignment, shift_before).await, "assigned");
        let request = "SELECT status FROM time_off_requests WHERE id = ?";
        assert_eq!(status_of(request, req_after).await, "cancelled");
        assert_eq!(status_of(request, req_upto).await, "pending");
    }

    #[tokio::test]
    async fn linked_termination_action_is_used_and_checked() {
        let (store, owner) = setup().await;
        let w = active_worker(&store, &owner, "FL", WorkerType::Employee).await;
        let other = active_worker(&store, &owner, "FL", WorkerType::Employee).await;
        let first = start_offboarding(&store, &owner, other, start_input("2026-03-10"))
            .await
            .unwrap();
        let action = first.offboarding.personnel_action_id.unwrap();

        let mut input = start_input("2026-03-10");
        input.personnel_action_id = Some(action);
        let err = start_offboarding(&store, &owner, w, input.clone())
            .await
            .unwrap_err();
        assert!(matches!(err, Error::Validation(_)), "{err:?}");

        input.personnel_action_id = Some(new_id());
        let err = start_offboarding(&store, &owner, w, input)
            .await
            .unwrap_err();
        assert!(matches!(err, Error::Validation(_)), "{err:?}");
    }
}
