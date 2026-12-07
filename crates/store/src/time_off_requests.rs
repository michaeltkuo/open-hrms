//! Time-off requests and approvals (WP-402).
//!
//! Permissions: a worker may create, read and cancel their own requests (`actor.is_self`).
//! Creating for someone else, reading others', approving, denying and cancelling an approved
//! request need `TimeOffApprove`. The team calendar needs `TimeOffApprove` or `SchedulesRead`.
//! Overriding a short balance on approval (`allow_negative`) needs the owner role.
//!
//! Balance rule for a balance-tracking type: the balance on the request's last day, minus the
//! minutes of other pending requests dated on or before that day, must cover the request. Approved
//! requests are already in the ledger (one usage entry per day), so they are not subtracted again.
//!
//! Approval posts one usage entry per day through `time_off::record_usage_in_tx`, referenced by the
//! request id. Cancelling an approved request posts positive adjustment entries for the same days.
//! Both happen in the same transaction as the status change.
use chrono::{DateTime, NaiveDate, Utc};
use hrms_core::auth::{AccessRole, Actor, Permission};
use hrms_core::ids::new_id;
use hrms_core::notifications::NewNotification;
use hrms_core::time_off::{LedgerEntry, LedgerKind};
use hrms_core::time_off_requests::*;
use hrms_core::{Error, FieldError, Result};
use uuid::Uuid;

use crate::Store;
use crate::audit;
use crate::db::{Tx, db_err, now};
use crate::notifications::notify;
use crate::scopes;
use crate::time_off;
use crate::webhooks;

const REQ: &str = "time_off_request";
const LEDGER: &str = "time_off_ledger";

fn field(name: &str, message: &str) -> Error {
    Error::Validation(vec![FieldError::new(name, message)])
}

fn corrupt(what: &str) -> Error {
    Error::Internal(format!("corrupt {what} in database"))
}

// ---------- row mapping ----------

#[derive(sqlx::FromRow)]
struct RequestRow {
    id: Uuid,
    organization_id: Uuid,
    worker_id: Uuid,
    type_id: Uuid,
    days: String,
    start_date: NaiveDate,
    end_date: NaiveDate,
    total_minutes: i64,
    note: Option<String>,
    status: String,
    decided_by: Option<Uuid>,
    decided_at: Option<DateTime<Utc>>,
    decision_note: Option<String>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

const COLS: &str = "id, organization_id, worker_id, type_id, days, start_date, end_date, total_minutes, note, status, decided_by, decided_at, decision_note, created_at, updated_at";

fn request_from_row(r: RequestRow) -> Result<TimeOffRequest> {
    Ok(TimeOffRequest {
        days: serde_json::from_str(&r.days).map_err(|_| corrupt("request days"))?,
        status: RequestStatus::parse(&r.status).ok_or_else(|| corrupt("request status"))?,
        id: r.id,
        organization_id: r.organization_id,
        worker_id: r.worker_id,
        type_id: r.type_id,
        start_date: r.start_date,
        end_date: r.end_date,
        total_minutes: r.total_minutes,
        note: r.note,
        decided_by: r.decided_by,
        decided_at: r.decided_at,
        decision_note: r.decision_note,
        created_at: r.created_at,
        updated_at: r.updated_at,
    })
}

/// The worker fields a request needs: the legal employer (for holidays), home location (for the
/// calendar filter) and the linked user (for notifications).
#[derive(sqlx::FromRow)]
struct WorkerRow {
    legal_employer_id: Uuid,
    user_id: Option<Uuid>,
}

/// The type fields a request needs.
#[derive(sqlx::FromRow)]
struct TypeRow {
    tracks_balance: bool,
    active: bool,
}

async fn load_worker(
    conn: &mut sqlx::sqlite::SqliteConnection,
    org: Uuid,
    worker_id: Uuid,
) -> Result<WorkerRow> {
    sqlx::query_as::<_, WorkerRow>(
        "SELECT w.legal_employer_id,
                (SELECT u.id FROM users u WHERE u.organization_id = w.organization_id AND u.worker_id = w.id LIMIT 1) AS user_id
         FROM workers w WHERE w.organization_id = ? AND w.id = ?",
    )
    .bind(org)
    .bind(worker_id)
    .fetch_optional(conn)
    .await
    .map_err(db_err)?
    .ok_or(Error::NotFound("worker"))
}

async fn load_type(
    conn: &mut sqlx::sqlite::SqliteConnection,
    org: Uuid,
    type_id: Uuid,
) -> Result<TypeRow> {
    sqlx::query_as::<_, TypeRow>(
        "SELECT tracks_balance, active FROM time_off_types WHERE organization_id = ? AND id = ?",
    )
    .bind(org)
    .bind(type_id)
    .fetch_optional(conn)
    .await
    .map_err(db_err)?
    .ok_or(Error::NotFound("time_off_type"))
}

async fn load_request(
    conn: &mut sqlx::sqlite::SqliteConnection,
    org: Uuid,
    id: Uuid,
) -> Result<TimeOffRequest> {
    let row = sqlx::query_as::<_, RequestRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {COLS} FROM time_off_requests WHERE organization_id = ? AND id = ?"
    )))
    .bind(org)
    .bind(id)
    .fetch_optional(conn)
    .await
    .map_err(db_err)?
    .ok_or(Error::NotFound(REQ))?;
    request_from_row(row)
}

/// Sum of ledger minutes for one worker and type dated on or before `on`. Same rule as
/// `time_off::balance`, read on the caller's connection (that function takes its own).
async fn ledger_balance(
    conn: &mut sqlx::sqlite::SqliteConnection,
    org: Uuid,
    worker_id: Uuid,
    type_id: Uuid,
    on: NaiveDate,
) -> Result<i64> {
    sqlx::query_scalar(
        "SELECT COALESCE(SUM(minutes), 0) FROM time_off_ledger
         WHERE organization_id = ? AND worker_id = ? AND type_id = ? AND date <= ?",
    )
    .bind(org)
    .bind(worker_id)
    .bind(type_id)
    .bind(on)
    .fetch_one(conn)
    .await
    .map_err(db_err)
}

/// Minutes of other pending requests of this worker and type that fall on or before `through`.
async fn pending_minutes_through(
    conn: &mut sqlx::sqlite::SqliteConnection,
    org: Uuid,
    worker_id: Uuid,
    type_id: Uuid,
    exclude: Uuid,
    through: NaiveDate,
) -> Result<i64> {
    let rows: Vec<String> = sqlx::query_scalar(
        "SELECT days FROM time_off_requests
         WHERE organization_id = ? AND worker_id = ? AND type_id = ? AND status = 'pending' AND id <> ?",
    )
    .bind(org)
    .bind(worker_id)
    .bind(type_id)
    .bind(exclude)
    .fetch_all(conn)
    .await
    .map_err(db_err)?;
    let mut total = 0;
    for days in rows {
        let days: Vec<DayPart> =
            serde_json::from_str(&days).map_err(|_| corrupt("request days"))?;
        total += minutes_through(&days, through);
    }
    Ok(total)
}

/// Fails with "not enough balance" unless the balance on the request's last day covers `needed`
/// after other pending requests are set aside.
async fn check_balance(
    conn: &mut sqlx::sqlite::SqliteConnection,
    org: Uuid,
    worker_id: Uuid,
    type_id: Uuid,
    exclude: Uuid,
    last_day: NaiveDate,
    needed: i64,
) -> Result<()> {
    let balance = ledger_balance(conn, org, worker_id, type_id, last_day).await?;
    let pending = pending_minutes_through(conn, org, worker_id, type_id, exclude, last_day).await?;
    if balance_covers(balance, pending, needed) {
        Ok(())
    } else {
        Err(field("days", "not enough balance"))
    }
}

/// Holiday dates of the worker's legal employer (and of every employer) within `first..=last`.
async fn holidays_in(
    conn: &mut sqlx::sqlite::SqliteConnection,
    org: Uuid,
    legal_employer_id: Uuid,
    first: NaiveDate,
    last: NaiveDate,
) -> Result<Vec<NaiveDate>> {
    sqlx::query_scalar(
        "SELECT date FROM holidays
         WHERE organization_id = ? AND (legal_employer_id IS NULL OR legal_employer_id = ?)
           AND date >= ? AND date <= ?
         ORDER BY date",
    )
    .bind(org)
    .bind(legal_employer_id)
    .bind(first)
    .bind(last)
    .fetch_all(conn)
    .await
    .map_err(db_err)
}

async fn write_status(tx: &mut Tx, r: &TimeOffRequest) -> Result<()> {
    sqlx::query(
        "UPDATE time_off_requests
         SET status = ?, decided_by = ?, decided_at = ?, decision_note = ?, updated_at = ?
         WHERE organization_id = ? AND id = ?",
    )
    .bind(r.status.as_str())
    .bind(r.decided_by)
    .bind(r.decided_at)
    .bind(&r.decision_note)
    .bind(r.updated_at)
    .bind(r.organization_id)
    .bind(r.id)
    .execute(&mut **tx)
    .await
    .map_err(db_err)?;
    Ok(())
}

/// Posts a positive adjustment that undoes one day of approved usage. Same row shape as the
/// ledger writes in `time_off`, which does not expose a positive posting to other packages.
async fn post_reversal(
    tx: &mut Tx,
    actor: &Actor,
    req: &TimeOffRequest,
    day: DayPart,
) -> Result<()> {
    let entry = LedgerEntry {
        id: new_id(),
        organization_id: actor.organization_id,
        worker_id: req.worker_id,
        type_id: req.type_id,
        date: day.date,
        minutes: day.minutes,
        kind: LedgerKind::Adjustment,
        reference: Some(format!("request:{}:cancel", req.id)),
        note: Some("Cancelled time-off request".into()),
        created_by: actor.user_id,
        created_at: now(),
    };
    sqlx::query(
        "INSERT INTO time_off_ledger (id, organization_id, worker_id, type_id, date, minutes, kind, reference, note, created_by, created_at)
         VALUES (?, ?, ?, ?, ?, ?, 'adjustment', ?, ?, ?, ?)",
    )
    .bind(entry.id)
    .bind(entry.organization_id)
    .bind(entry.worker_id)
    .bind(entry.type_id)
    .bind(entry.date)
    .bind(entry.minutes)
    .bind(&entry.reference)
    .bind(&entry.note)
    .bind(entry.created_by)
    .bind(entry.created_at)
    .execute(&mut **tx)
    .await
    .map_err(db_err)?;
    audit::record(
        tx,
        actor,
        LedgerKind::Adjustment.as_str(),
        LEDGER,
        entry.id,
        None::<&()>,
        Some(&entry),
    )
    .await
}

fn can_read(actor: &Actor, req: &TimeOffRequest) -> bool {
    actor.is_self(req.worker_id) || actor.has(Permission::TimeOffApprove)
}

// ---------- services ----------

/// Creates a pending request. Holiday dates of the worker's legal employer are dropped and listed
/// in the response. Needs the worker themself or `TimeOffApprove`. Emits nothing; audited.
pub async fn create_time_off_request(
    store: &Store,
    actor: &Actor,
    input: NewTimeOffRequest,
) -> Result<CreatedTimeOffRequest> {
    if !actor.is_self(input.worker_id) {
        actor.require(Permission::TimeOffApprove)?;
    }
    validate_new_time_off_request(&input)?;
    let org = actor.organization_id;
    let mut tx = store.begin().await?;
    let worker = load_worker(&mut tx, org, input.worker_id)
        .await
        .map_err(|_| field("worker_id", "does not exist"))?;
    scopes::require_in_scope(&mut tx, actor, input.worker_id).await?;
    let ty = load_type(&mut tx, org, input.type_id)
        .await
        .map_err(|_| field("type_id", "does not exist"))?;
    if !ty.active {
        return Err(field("type_id", "is not active"));
    }
    let (first, last) = span(&input.days).ok_or_else(|| field("days", "must not be empty"))?;
    let holidays = holidays_in(&mut tx, org, worker.legal_employer_id, first, last).await?;
    let (kept, skipped) = split_holidays(&input.days, &holidays);
    let (start, end) =
        span(&kept).ok_or_else(|| field("days", "every requested day is a holiday"))?;
    let total = total_minutes(&kept);
    if ty.tracks_balance {
        check_balance(
            &mut tx,
            org,
            input.worker_id,
            input.type_id,
            Uuid::nil(),
            end,
            total,
        )
        .await?;
    }
    let t = now();
    let req = TimeOffRequest {
        id: new_id(),
        organization_id: org,
        worker_id: input.worker_id,
        type_id: input.type_id,
        days: kept,
        start_date: start,
        end_date: end,
        total_minutes: total,
        note: input
            .note
            .map(|n| n.trim().to_string())
            .filter(|n| !n.is_empty()),
        status: RequestStatus::Pending,
        decided_by: None,
        decided_at: None,
        decision_note: None,
        created_at: t,
        updated_at: t,
    };
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "INSERT INTO time_off_requests ({COLS}) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"
    )))
    .bind(req.id)
    .bind(req.organization_id)
    .bind(req.worker_id)
    .bind(req.type_id)
    .bind(serde_json::to_string(&req.days).map_err(Error::internal)?)
    .bind(req.start_date)
    .bind(req.end_date)
    .bind(req.total_minutes)
    .bind(&req.note)
    .bind(req.status.as_str())
    .bind(req.decided_by)
    .bind(req.decided_at)
    .bind(&req.decision_note)
    .bind(req.created_at)
    .bind(req.updated_at)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    audit::record(
        &mut tx,
        actor,
        "create",
        REQ,
        req.id,
        None::<&()>,
        Some(&req),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(CreatedTimeOffRequest {
        request: req,
        skipped_holidays: skipped,
    })
}

/// One request. The worker themself or `TimeOffApprove`; another org's id is `NotFound`.
pub async fn get_time_off_request(
    store: &Store,
    actor: &Actor,
    id: Uuid,
) -> Result<TimeOffRequest> {
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    let req = load_request(&mut conn, actor.organization_id, id).await?;
    if !can_read(actor, &req) {
        return Err(Error::Forbidden(Permission::TimeOffApprove.as_str().into()));
    }
    scopes::require_in_scope(&mut conn, actor, req.worker_id).await?;
    Ok(req)
}

/// Requests, newest first. Approvers see all of them. Anyone else may list only their own by
/// passing their own `worker_id`.
pub async fn list_time_off_requests(
    store: &Store,
    actor: &Actor,
    worker_id: Option<Uuid>,
    status: Option<RequestStatus>,
) -> Result<Vec<TimeOffRequest>> {
    if !actor.has(Permission::TimeOffApprove) {
        match worker_id {
            Some(w) if actor.is_self(w) => {}
            _ => return Err(Error::Forbidden(Permission::TimeOffApprove.as_str().into())),
        }
    }
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    if let Some(w) = worker_id {
        scopes::require_in_scope(&mut conn, actor, w).await?;
    }
    let scope = scopes::with_self(scopes::worker_scope(&mut conn, actor).await?, actor);
    let (scope_sql, scope_ids) = scopes::scope_clause("worker_id", &scope);
    let mut query = sqlx::query_as::<_, RequestRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {COLS} FROM time_off_requests
         WHERE organization_id = ? AND (? IS NULL OR worker_id = ?) AND (? IS NULL OR status = ?){scope_sql}
         ORDER BY start_date DESC, created_at DESC"
    )))
    .bind(actor.organization_id)
    .bind(worker_id)
    .bind(worker_id)
    .bind(status.map(|s| s.as_str()))
    .bind(status.map(|s| s.as_str()));
    for id in &scope_ids {
        query = query.bind(*id);
    }
    let rows = query.fetch_all(&mut *conn).await.map_err(db_err)?;
    rows.into_iter().map(request_from_row).collect()
}

/// Approves a pending request. Needs `TimeOffApprove`. For a balance-tracking type, writes one
/// usage entry per day and checks the balance first, unless the owner sets `allow_negative`.
/// Notifies the worker's user (in-app) and emits `time_off.approved`.
pub async fn approve_time_off_request(
    store: &Store,
    actor: &Actor,
    id: Uuid,
    input: ApproveTimeOffRequest,
) -> Result<TimeOffRequest> {
    actor.require(Permission::TimeOffApprove)?;
    validate_approve_time_off_request(&input)?;
    if input.allow_negative && !actor.roles.contains(&AccessRole::Owner) {
        return Err(Error::Forbidden(
            "allow_negative needs the owner role".into(),
        ));
    }
    let org = actor.organization_id;
    let mut tx = store.begin().await?;
    let mut req = load_request(&mut tx, org, id).await?;
    if actor.is_self(req.worker_id) {
        return Err(Error::Forbidden(
            "you cannot approve your own time-off request".into(),
        ));
    }
    scopes::require_in_scope(&mut tx, actor, req.worker_id).await?;
    if req.status != RequestStatus::Pending {
        return Err(Error::Conflict(format!(
            "request is {}, not pending",
            req.status.as_str()
        )));
    }
    let worker = load_worker(&mut tx, org, req.worker_id).await?;
    let ty = load_type(&mut tx, org, req.type_id).await?;
    if ty.tracks_balance {
        if !input.allow_negative {
            check_balance(
                &mut tx,
                org,
                req.worker_id,
                req.type_id,
                req.id,
                req.end_date,
                req.total_minutes,
            )
            .await?;
        }
        for day in &req.days {
            time_off::record_usage_in_tx(
                &mut tx,
                actor,
                req.worker_id,
                req.type_id,
                day.date,
                day.minutes,
                Some(req.id.to_string()),
            )
            .await?;
        }
    }
    let before = req.clone();
    let t = now();
    req.status = RequestStatus::Approved;
    req.decided_by = Some(actor.user_id);
    req.decided_at = Some(t);
    req.decision_note = input
        .note
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty());
    req.updated_at = t;
    write_status(&mut tx, &req).await?;
    audit::record(
        &mut tx,
        actor,
        "approve",
        REQ,
        req.id,
        Some(&before),
        Some(&req),
    )
    .await?;
    if let Some(user_id) = worker.user_id {
        notify(
            &mut tx,
            NewNotification {
                organization_id: org,
                user_id: Some(user_id),
                email_to: None,
                kind: "time_off.approved".into(),
                title: "Time off approved".into(),
                body: format!(
                    "Your time-off request from {} to {} was approved.",
                    req.start_date, req.end_date
                ),
                link: None,
            },
        )
        .await?;
    }
    webhooks::emit(
        &mut tx,
        org,
        "time_off.approved",
        serde_json::json!({
            "request_id": req.id,
            "worker_id": req.worker_id,
            "type_id": req.type_id,
            "start_date": req.start_date,
            "end_date": req.end_date,
            "total_minutes": req.total_minutes,
        }),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(req)
}

/// Denies a pending request. Needs `TimeOffApprove`. The note is required.
pub async fn deny_time_off_request(
    store: &Store,
    actor: &Actor,
    id: Uuid,
    input: DenyTimeOffRequest,
) -> Result<TimeOffRequest> {
    actor.require(Permission::TimeOffApprove)?;
    validate_deny_time_off_request(&input)?;
    let org = actor.organization_id;
    let mut tx = store.begin().await?;
    let mut req = load_request(&mut tx, org, id).await?;
    if actor.is_self(req.worker_id) {
        return Err(Error::Forbidden(
            "you cannot deny your own time-off request".into(),
        ));
    }
    scopes::require_in_scope(&mut tx, actor, req.worker_id).await?;
    if req.status != RequestStatus::Pending {
        return Err(Error::Conflict(format!(
            "request is {}, not pending",
            req.status.as_str()
        )));
    }
    let worker = load_worker(&mut tx, org, req.worker_id).await?;
    let before = req.clone();
    let t = now();
    req.status = RequestStatus::Denied;
    req.decided_by = Some(actor.user_id);
    req.decided_at = Some(t);
    req.decision_note = Some(input.note.trim().to_string());
    req.updated_at = t;
    write_status(&mut tx, &req).await?;
    audit::record(
        &mut tx,
        actor,
        "deny",
        REQ,
        req.id,
        Some(&before),
        Some(&req),
    )
    .await?;
    if let Some(user_id) = worker.user_id {
        notify(
            &mut tx,
            NewNotification {
                organization_id: org,
                user_id: Some(user_id),
                email_to: None,
                kind: "time_off.denied".into(),
                title: "Time off denied".into(),
                body: format!(
                    "Your time-off request from {} to {} was denied: {}",
                    req.start_date,
                    req.end_date,
                    req.decision_note.as_deref().unwrap_or_default()
                ),
                link: Some("/me/time-off".into()),
            },
        )
        .await?;
    }
    tx.commit().await.map_err(db_err)?;
    Ok(req)
}

/// Cancels a request. The worker may cancel their own pending request. An approver may cancel a
/// pending or an approved one; cancelling an approved one posts positive adjustments that reverse
/// its usage. Denied and cancelled requests cannot be cancelled again.
pub async fn cancel_time_off_request(
    store: &Store,
    actor: &Actor,
    id: Uuid,
) -> Result<TimeOffRequest> {
    let org = actor.organization_id;
    let mut tx = store.begin().await?;
    let req = load_request(&mut tx, org, id).await?;
    let approver = actor.has(Permission::TimeOffApprove);
    if !approver && !actor.is_self(req.worker_id) {
        return Err(Error::Forbidden(Permission::TimeOffApprove.as_str().into()));
    }
    scopes::require_in_scope(&mut tx, actor, req.worker_id).await?;
    match req.status {
        RequestStatus::Pending => {}
        RequestStatus::Approved if approver => {}
        RequestStatus::Approved => {
            return Err(Error::Forbidden(
                "only an approver can cancel an approved request".into(),
            ));
        }
        RequestStatus::Denied | RequestStatus::Cancelled => {
            return Err(Error::Conflict(format!(
                "request is {}, cannot cancel",
                req.status.as_str()
            )));
        }
    }
    let req = cancel_in_tx(&mut tx, actor, req).await?;
    tx.commit().await.map_err(db_err)?;
    Ok(req)
}

/// Writes a cancellation inside the caller's transaction: an approved request first has its usage
/// reversed (for a balance-tracking type), then it is set cancelled and audited. The caller checks
/// permission and status.
async fn cancel_in_tx(
    tx: &mut Tx,
    actor: &Actor,
    mut req: TimeOffRequest,
) -> Result<TimeOffRequest> {
    if req.status == RequestStatus::Approved {
        let ty = load_type(tx, actor.organization_id, req.type_id).await?;
        if ty.tracks_balance {
            for day in req.days.clone() {
                post_reversal(tx, actor, &req, day).await?;
            }
        }
    }
    let before = req.clone();
    let t = now();
    req.status = RequestStatus::Cancelled;
    req.decided_by = Some(actor.user_id);
    req.decided_at = Some(t);
    req.updated_at = t;
    write_status(tx, &req).await?;
    audit::record(tx, actor, "cancel", REQ, req.id, Some(&before), Some(&req)).await?;
    Ok(req)
}

/// Cancels the worker's approved time-off requests that start after `last_day`, inside the caller's
/// transaction (used when an offboarding starts). Each one is cancelled the same way an approver's
/// cancel does, so its usage is reversed and the hours return to the balance. Returns how many were
/// cancelled. The caller checks permission.
pub async fn cancel_approved_after_in_tx(
    tx: &mut Tx,
    actor: &Actor,
    worker_id: Uuid,
    last_day: NaiveDate,
) -> Result<usize> {
    let org = actor.organization_id;
    let ids: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM time_off_requests
         WHERE organization_id = ? AND worker_id = ? AND status = 'approved' AND start_date > ?
         ORDER BY start_date, id",
    )
    .bind(org)
    .bind(worker_id)
    .bind(last_day)
    .fetch_all(&mut **tx)
    .await
    .map_err(db_err)?;
    for id in &ids {
        let req = load_request(tx, org, *id).await?;
        cancel_in_tx(tx, actor, req).await?;
    }
    Ok(ids.len())
}

/// Pending and approved requests overlapping `from..=to`, for the team view. `location_id` keeps
/// only workers whose home location is that one. Needs `TimeOffApprove` or `SchedulesRead`.
pub async fn calendar(
    store: &Store,
    actor: &Actor,
    from: NaiveDate,
    to: NaiveDate,
    location_id: Option<Uuid>,
) -> Result<Vec<TimeOffRequest>> {
    if !(actor.has(Permission::TimeOffApprove) || actor.has(Permission::SchedulesRead)) {
        return Err(Error::Forbidden("TimeOffApprove or SchedulesRead".into()));
    }
    if to < from {
        return Err(field("to", "must be on or after from"));
    }
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    let rows = sqlx::query_as::<_, RequestRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {COLS} FROM time_off_requests
         WHERE organization_id = ? AND status IN ('pending', 'approved')
           AND start_date <= ? AND end_date >= ?
           AND (? IS NULL OR worker_id IN (
                SELECT id FROM workers WHERE organization_id = ? AND home_location_id = ?))
         ORDER BY start_date, worker_id"
    )))
    .bind(actor.organization_id)
    .bind(to)
    .bind(from)
    .bind(location_id)
    .bind(actor.organization_id)
    .bind(location_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;
    rows.into_iter().map(request_from_row).collect()
}

/// Approved time off of one worker, one row per day that falls in `from..=to`:
/// (date, type id, minutes, paid). For pay runs (WP-404). No permission check: the caller has one.
pub async fn approved_minutes_in_range(
    store: &Store,
    org: Uuid,
    worker_id: Uuid,
    from: NaiveDate,
    to: NaiveDate,
) -> Result<Vec<(NaiveDate, Uuid, i64, bool)>> {
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    let rows: Vec<(String, Uuid, bool)> = sqlx::query_as(
        "SELECT r.days, r.type_id, t.paid
         FROM time_off_requests r
         JOIN time_off_types t ON t.id = r.type_id AND t.organization_id = r.organization_id
         WHERE r.organization_id = ? AND r.worker_id = ? AND r.status = 'approved'
           AND r.start_date <= ? AND r.end_date >= ?",
    )
    .bind(org)
    .bind(worker_id)
    .bind(to)
    .bind(from)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;
    let mut out = Vec::new();
    for (days, type_id, paid) in rows {
        let days: Vec<DayPart> =
            serde_json::from_str(&days).map_err(|_| corrupt("request days"))?;
        for d in days.iter().filter(|d| d.date >= from && d.date <= to) {
            out.push((d.date, type_id, d.minutes, paid));
        }
    }
    out.sort_by_key(|r| r.0);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{actor_with, bootstrap, setup};
    use crate::users::{NewUser, authenticate, create_token, create_user};
    use hrms_core::auth::ActorType;
    use hrms_core::organization::{Address, NewLegalEmployer, NewWorkLocation};
    use hrms_core::time_off::{AdjustBalance, NewHoliday, NewTimeOffType, UpdateTimeOffType};
    use hrms_core::workers::{FlsaStatus, NewWorker, WorkerStatus, WorkerType};

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    fn addr() -> Address {
        Address {
            line1: "1 Main St".into(),
            line2: None,
            city: "Orlando".into(),
            state: "FL".into(),
            postal_code: "32801".into(),
        }
    }

    fn part(date: NaiveDate, minutes: i64) -> DayPart {
        DayPart { date, minutes }
    }

    struct Fixture {
        store: Store,
        owner: Actor,
        employer: Uuid,
        location: Uuid,
        vacation: Uuid,
    }

    async fn fixture() -> Fixture {
        let (store, owner) = setup().await;
        let e = crate::organization::create_legal_employer(
            &store,
            &owner,
            NewLegalEmployer {
                name: "Studio LLC".into(),
                ein: None,
                address: addr(),
            },
        )
        .await
        .unwrap();
        let l = crate::organization::create_work_location(
            &store,
            &owner,
            NewWorkLocation {
                legal_employer_id: e.id,
                name: "HQ".into(),
                address: addr(),
                time_zone: "America/New_York".into(),
            },
        )
        .await
        .unwrap();
        let vacation = time_off::create_time_off_type(
            &store,
            &owner,
            NewTimeOffType {
                name: "Vacation".into(),
                code: "VAC".into(),
                paid: true,
                tracks_balance: true,
            },
        )
        .await
        .unwrap()
        .id;
        Fixture {
            store,
            owner,
            employer: e.id,
            location: l.id,
            vacation,
        }
    }

    /// A worker of the fixture's employer at `location`.
    async fn worker(f: &Fixture, location: Option<Uuid>) -> Uuid {
        let n = hrms_core::ids::new_id();
        crate::workers::create_worker(
            &f.store,
            &f.owner,
            NewWorker {
                legal_first_name: "Ana".into(),
                legal_middle_name: None,
                legal_last_name: "Lee".into(),
                preferred_name: None,
                email: Some(format!("{n}@test.dev")),
                phone: None,
                address: None,
                custom_fields: Default::default(),
                worker_type: WorkerType::Employee,
                status: WorkerStatus::Candidate,
                legal_employer_id: f.employer,
                home_location_id: location,
                department_id: None,
                manager_id: None,
                flsa_status: Some(FlsaStatus::NonExempt),
                contractor_entity: None,
                business_name: None,
                start_date: None,
                end_date: None,
            },
        )
        .await
        .unwrap()
        .id
    }

    /// A signed-in account linked to `worker` with the given roles.
    async fn self_actor(f: &Fixture, worker: Uuid, roles: &[AccessRole]) -> Actor {
        let u = create_user(
            &f.store,
            &f.owner,
            NewUser {
                email: format!("{}@test.dev", hrms_core::ids::new_id()),
                display_name: "Worker".into(),
                password: None,
                roles: if roles.is_empty() {
                    vec![AccessRole::Employee]
                } else {
                    roles.to_vec()
                },
                worker_id: Some(worker),
            },
        )
        .await
        .unwrap();
        let t = create_token(&f.store, &f.owner, u.id, "test", ActorType::User)
            .await
            .unwrap();
        authenticate(&f.store, &t).await.unwrap()
    }

    async fn grant(f: &Fixture, worker: Uuid, minutes: i64) {
        time_off::adjust_balance(
            &f.store,
            &f.owner,
            worker,
            AdjustBalance {
                type_id: f.vacation,
                minutes,
                note: "Starting balance".into(),
            },
        )
        .await
        .unwrap();
    }

    async fn balance_on(f: &Fixture, worker: Uuid, on: NaiveDate) -> i64 {
        time_off::balance(&f.store, &f.owner, worker, f.vacation, on)
            .await
            .unwrap()
    }

    async fn request(
        f: &Fixture,
        actor: &Actor,
        worker: Uuid,
        type_id: Uuid,
        days: Vec<DayPart>,
    ) -> Result<CreatedTimeOffRequest> {
        create_time_off_request(
            &f.store,
            actor,
            NewTimeOffRequest {
                worker_id: worker,
                type_id,
                days,
                note: None,
            },
        )
        .await
    }

    /// A pending vacation request created by the approver on the worker's behalf.
    async fn pending(f: &Fixture, worker: Uuid, days: Vec<DayPart>) -> TimeOffRequest {
        request(f, &f.owner, worker, f.vacation, days)
            .await
            .unwrap()
            .request
    }

    fn approve_opts() -> ApproveTimeOffRequest {
        ApproveTimeOffRequest {
            allow_negative: false,
            note: None,
        }
    }

    fn is_validation(e: &Error, name: &str) -> bool {
        matches!(e, Error::Validation(fs) if fs.iter().any(|x| x.field == name))
    }

    #[tokio::test]
    async fn create_is_pending_audited_and_leaves_balance_alone() {
        let f = fixture().await;
        let w = worker(&f, Some(f.location)).await;
        grant(&f, w, 960).await;
        let me = self_actor(&f, w, &[]).await;
        let out = request(&f, &me, w, f.vacation, vec![part(d(2030, 7, 1), 480)])
            .await
            .unwrap();
        let r = out.request;
        assert_eq!(r.status, RequestStatus::Pending);
        assert_eq!(r.total_minutes, 480);
        assert_eq!(r.start_date, d(2030, 7, 1));
        assert_eq!(r.end_date, d(2030, 7, 1));
        assert_eq!(r.decided_by, None);
        assert!(out.skipped_holidays.is_empty());
        assert_eq!(balance_on(&f, w, d(2030, 12, 31)).await, 960);
        let audited: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM audit_log WHERE entity_id = ? AND action = 'create'",
        )
        .bind(r.id)
        .fetch_one(&f.store.pool)
        .await
        .unwrap();
        assert_eq!(audited, 1);
    }

    #[tokio::test]
    async fn create_validation_failures() {
        let f = fixture().await;
        let w = worker(&f, None).await;
        grant(&f, w, 960).await;
        assert!(matches!(
            request(&f, &f.owner, w, f.vacation, vec![]).await,
            Err(Error::Validation(_))
        ));
        let missing_type = request(&f, &f.owner, w, Uuid::nil(), vec![part(d(2030, 7, 1), 60)])
            .await
            .unwrap_err();
        assert!(is_validation(&missing_type, "type_id"));
        let missing_worker = request(
            &f,
            &f.owner,
            Uuid::nil(),
            f.vacation,
            vec![part(d(2030, 7, 1), 60)],
        )
        .await
        .unwrap_err();
        assert!(is_validation(&missing_worker, "worker_id"));
        update_type_active(&f, false).await;
        let inactive = request(&f, &f.owner, w, f.vacation, vec![part(d(2030, 7, 1), 60)])
            .await
            .unwrap_err();
        assert!(is_validation(&inactive, "type_id"));
    }

    async fn update_type_active(f: &Fixture, active: bool) {
        time_off::update_time_off_type(
            &f.store,
            &f.owner,
            f.vacation,
            UpdateTimeOffType {
                active: Some(active),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn create_for_someone_else_needs_approval_permission() {
        let f = fixture().await;
        let a = worker(&f, None).await;
        let b = worker(&f, None).await;
        grant(&f, b, 960).await;
        let me = self_actor(&f, a, &[]).await;
        assert!(matches!(
            request(&f, &me, b, f.vacation, vec![part(d(2030, 7, 1), 60)]).await,
            Err(Error::Forbidden(_))
        ));
        let hr = actor_with(&f.store, &f.owner, &[AccessRole::HrAdmin]).await;
        assert!(
            request(&f, &hr, b, f.vacation, vec![part(d(2030, 7, 1), 60)])
                .await
                .is_ok()
        );
    }

    #[tokio::test]
    async fn other_org_cannot_see_or_act_on_requests() {
        let f = fixture().await;
        let w = worker(&f, None).await;
        grant(&f, w, 960).await;
        let mine = pending(&f, w, vec![part(d(2030, 7, 1), 60)]).await;

        let other = bootstrap(&f.store).await;
        let outsider = authenticate(&f.store, &other.token).await.unwrap();
        assert!(is_validation(
            &request(&f, &outsider, w, f.vacation, vec![part(d(2030, 7, 2), 60)])
                .await
                .unwrap_err(),
            "worker_id"
        ));
        assert!(matches!(
            get_time_off_request(&f.store, &outsider, mine.id).await,
            Err(Error::NotFound(_))
        ));
        assert!(
            list_time_off_requests(&f.store, &outsider, None, None)
                .await
                .unwrap()
                .is_empty()
        );
        assert!(matches!(
            approve_time_off_request(&f.store, &outsider, mine.id, approve_opts()).await,
            Err(Error::NotFound(_))
        ));
    }

    #[tokio::test]
    async fn balance_check_counts_pending_requests_up_to_their_day() {
        let f = fixture().await;
        let w = worker(&f, None).await;
        grant(&f, w, 960).await;
        request(&f, &f.owner, w, f.vacation, vec![part(d(2030, 7, 1), 480)])
            .await
            .unwrap();
        // 960 minus the pending 480 leaves 480.
        let short = request(&f, &f.owner, w, f.vacation, vec![part(d(2030, 7, 2), 481)])
            .await
            .unwrap_err();
        assert!(matches!(&short, Error::Validation(fs) if fs[0].message == "not enough balance"));
        request(&f, &f.owner, w, f.vacation, vec![part(d(2030, 7, 2), 480)])
            .await
            .unwrap();
        // A request on an earlier day is not reduced by pending requests that start later.
        request(&f, &f.owner, w, f.vacation, vec![part(d(2030, 6, 1), 960)])
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn untracked_type_skips_the_balance_check_and_the_ledger() {
        let f = fixture().await;
        let w = worker(&f, None).await;
        let unpaid = time_off::create_time_off_type(
            &f.store,
            &f.owner,
            NewTimeOffType {
                name: "Unpaid leave".into(),
                code: "UNPAID".into(),
                paid: false,
                tracks_balance: false,
            },
        )
        .await
        .unwrap()
        .id;
        let r = request(&f, &f.owner, w, unpaid, vec![part(d(2030, 7, 1), 480)])
            .await
            .unwrap()
            .request;
        approve_time_off_request(&f.store, &f.owner, r.id, approve_opts())
            .await
            .unwrap();
        assert!(
            time_off::ledger(&f.store, &f.owner, w, unpaid)
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn holidays_of_the_employer_are_skipped_and_reported() {
        let f = fixture().await;
        let w = worker(&f, None).await;
        grant(&f, w, 960).await;
        let other_employer = crate::organization::create_legal_employer(
            &f.store,
            &f.owner,
            NewLegalEmployer {
                name: "Other LLC".into(),
                ein: None,
                address: addr(),
            },
        )
        .await
        .unwrap()
        .id;
        for (employer, date, name) in [
            (Some(f.employer), d(2030, 7, 4), "Our day"),
            (None, d(2030, 7, 5), "Everyone's day"),
            (Some(other_employer), d(2030, 7, 6), "Their day"),
        ] {
            time_off::create_holiday(
                &f.store,
                &f.owner,
                NewHoliday {
                    legal_employer_id: employer,
                    date,
                    name: name.into(),
                    paid: true,
                },
            )
            .await
            .unwrap();
        }
        let out = request(
            &f,
            &f.owner,
            w,
            f.vacation,
            vec![
                part(d(2030, 7, 3), 480),
                part(d(2030, 7, 4), 480),
                part(d(2030, 7, 5), 480),
                part(d(2030, 7, 6), 480),
            ],
        )
        .await
        .unwrap();
        assert_eq!(out.skipped_holidays, vec![d(2030, 7, 4), d(2030, 7, 5)]);
        assert_eq!(out.request.total_minutes, 960);
        assert_eq!(out.request.start_date, d(2030, 7, 3));
        assert_eq!(out.request.end_date, d(2030, 7, 6));
        assert_eq!(out.request.days.len(), 2);

        let all_holidays = request(&f, &f.owner, w, f.vacation, vec![part(d(2030, 7, 4), 480)])
            .await
            .unwrap_err();
        assert!(is_validation(&all_holidays, "days"));
    }

    #[tokio::test]
    async fn approvers_cannot_approve_or_deny_their_own_time_off() {
        let f = fixture().await;
        let w = worker(&f, None).await;
        grant(&f, w, 960).await;
        // The worker's own user, with an approver role: holds the permission but is still the worker.
        let boss = self_actor(&f, w, &[AccessRole::Manager]).await;
        let r = request(&f, &boss, w, f.vacation, vec![part(d(2030, 7, 1), 60)])
            .await
            .unwrap()
            .request;
        assert!(matches!(
            approve_time_off_request(&f.store, &boss, r.id, approve_opts()).await,
            Err(Error::Forbidden(m)) if m == "you cannot approve your own time-off request"
        ));
        assert!(matches!(
            deny_time_off_request(
                &f.store,
                &boss,
                r.id,
                DenyTimeOffRequest { note: "No".into() }
            )
            .await,
            Err(Error::Forbidden(m)) if m == "you cannot deny your own time-off request"
        ));
        // Someone else can still decide it, and nothing was changed by the refused attempts.
        let ap = approve_time_off_request(&f.store, &f.owner, r.id, approve_opts())
            .await
            .unwrap();
        assert_eq!(ap.status, RequestStatus::Approved);
    }

    #[tokio::test]
    async fn approve_posts_usage_notifies_and_emits() {
        let f = fixture().await;
        let w = worker(&f, None).await;
        grant(&f, w, 960).await;
        let me = self_actor(&f, w, &[]).await;
        let r = request(
            &f,
            &me,
            w,
            f.vacation,
            vec![part(d(2030, 7, 1), 480), part(d(2030, 7, 2), 240)],
        )
        .await
        .unwrap()
        .request;
        let ap = approve_time_off_request(
            &f.store,
            &f.owner,
            r.id,
            ApproveTimeOffRequest {
                allow_negative: false,
                note: Some("Enjoy".into()),
            },
        )
        .await
        .unwrap();
        assert_eq!(ap.status, RequestStatus::Approved);
        assert_eq!(ap.decided_by, Some(f.owner.user_id));
        assert_eq!(ap.decision_note.as_deref(), Some("Enjoy"));
        assert_eq!(balance_on(&f, w, d(2030, 12, 31)).await, 240);

        let tag = r.id.to_string();
        let usage: Vec<LedgerEntry> = time_off::ledger(&f.store, &f.owner, w, f.vacation)
            .await
            .unwrap()
            .into_iter()
            .filter(|e| e.kind == LedgerKind::Used)
            .collect();
        assert_eq!(usage.len(), 2);
        assert!(
            usage
                .iter()
                .all(|e| e.reference.as_deref() == Some(tag.as_str()))
        );
        assert_eq!(usage.iter().map(|e| e.minutes).sum::<i64>(), -720);

        let notes: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM notifications WHERE user_id = ?")
            .bind(me.user_id)
            .fetch_one(&f.store.pool)
            .await
            .unwrap();
        assert_eq!(notes, 1);
        let events: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM webhook_events WHERE event = 'time_off.approved'",
        )
        .fetch_one(&f.store.pool)
        .await
        .unwrap();
        assert_eq!(events, 1);
    }

    #[tokio::test]
    async fn approval_checks_balance_and_owner_override() {
        let f = fixture().await;
        let w = worker(&f, None).await;
        grant(&f, w, 480).await;
        let r = pending(&f, w, vec![part(d(2030, 7, 1), 480)]).await;
        time_off::adjust_balance(
            &f.store,
            &f.owner,
            w,
            AdjustBalance {
                type_id: f.vacation,
                minutes: -480,
                note: "Clawback".into(),
            },
        )
        .await
        .unwrap();
        let hr = actor_with(&f.store, &f.owner, &[AccessRole::HrAdmin]).await;
        let short = approve_time_off_request(&f.store, &f.owner, r.id, approve_opts())
            .await
            .unwrap_err();
        assert!(is_validation(&short, "days"));
        let hr_override = approve_time_off_request(
            &f.store,
            &hr,
            r.id,
            ApproveTimeOffRequest {
                allow_negative: true,
                note: None,
            },
        )
        .await
        .unwrap_err();
        assert!(matches!(hr_override, Error::Forbidden(_)));
        approve_time_off_request(
            &f.store,
            &f.owner,
            r.id,
            ApproveTimeOffRequest {
                allow_negative: true,
                note: None,
            },
        )
        .await
        .unwrap();
        assert_eq!(balance_on(&f, w, d(2030, 12, 31)).await, -480);
    }

    #[tokio::test]
    async fn approve_needs_approver_and_a_pending_request() {
        let f = fixture().await;
        let w = worker(&f, None).await;
        grant(&f, w, 960).await;
        let r = pending(&f, w, vec![part(d(2030, 7, 1), 60)]).await;
        let me = self_actor(&f, w, &[]).await;
        assert!(matches!(
            approve_time_off_request(&f.store, &me, r.id, approve_opts()).await,
            Err(Error::Forbidden(_))
        ));
        approve_time_off_request(&f.store, &f.owner, r.id, approve_opts())
            .await
            .unwrap();
        assert!(matches!(
            approve_time_off_request(&f.store, &f.owner, r.id, approve_opts()).await,
            Err(Error::Conflict(_))
        ));
    }

    #[tokio::test]
    async fn deny_needs_a_note_and_a_pending_request() {
        let f = fixture().await;
        let w = worker(&f, None).await;
        grant(&f, w, 960).await;
        let r = pending(&f, w, vec![part(d(2030, 7, 1), 60)]).await;
        let me = self_actor(&f, w, &[]).await;
        assert!(is_validation(
            &deny_time_off_request(
                &f.store,
                &f.owner,
                r.id,
                DenyTimeOffRequest { note: "  ".into() }
            )
            .await
            .unwrap_err(),
            "note"
        ));
        assert!(matches!(
            deny_time_off_request(
                &f.store,
                &me,
                r.id,
                DenyTimeOffRequest { note: "No".into() }
            )
            .await,
            Err(Error::Forbidden(_))
        ));
        let denied = deny_time_off_request(
            &f.store,
            &f.owner,
            r.id,
            DenyTimeOffRequest {
                note: "Team offsite".into(),
            },
        )
        .await
        .unwrap();
        assert_eq!(denied.status, RequestStatus::Denied);
        assert_eq!(denied.decision_note.as_deref(), Some("Team offsite"));
        // The worker's user gets an in-app notification that links to their time-off page.
        let (kind, link): (String, Option<String>) =
            sqlx::query_as("SELECT kind, link FROM notifications WHERE user_id = ?")
                .bind(me.user_id)
                .fetch_one(&f.store.pool)
                .await
                .unwrap();
        assert_eq!(kind, "time_off.denied");
        assert_eq!(link.as_deref(), Some("/me/time-off"));
        assert!(matches!(
            approve_time_off_request(&f.store, &f.owner, r.id, approve_opts()).await,
            Err(Error::Conflict(_))
        ));
        assert!(matches!(
            cancel_time_off_request(&f.store, &me, r.id).await,
            Err(Error::Conflict(_))
        ));
        assert_eq!(balance_on(&f, w, d(2030, 12, 31)).await, 960);
    }

    #[tokio::test]
    async fn worker_cancels_pending_only() {
        let f = fixture().await;
        let w = worker(&f, None).await;
        let other = worker(&f, None).await;
        grant(&f, w, 960).await;
        let r = pending(&f, w, vec![part(d(2030, 7, 1), 60)]).await;
        let stranger = self_actor(&f, other, &[]).await;
        assert!(matches!(
            cancel_time_off_request(&f.store, &stranger, r.id).await,
            Err(Error::Forbidden(_))
        ));
        let me = self_actor(&f, w, &[]).await;
        let c = cancel_time_off_request(&f.store, &me, r.id).await.unwrap();
        assert_eq!(c.status, RequestStatus::Cancelled);
        assert!(matches!(
            cancel_time_off_request(&f.store, &me, r.id).await,
            Err(Error::Conflict(_))
        ));
    }

    #[tokio::test]
    async fn cancelling_an_approved_request_restores_the_balance() {
        let f = fixture().await;
        let w = worker(&f, None).await;
        grant(&f, w, 960).await;
        let me = self_actor(&f, w, &[]).await;
        let r = pending(
            &f,
            w,
            vec![part(d(2030, 7, 1), 480), part(d(2030, 7, 2), 480)],
        )
        .await;
        approve_time_off_request(&f.store, &f.owner, r.id, approve_opts())
            .await
            .unwrap();
        assert_eq!(balance_on(&f, w, d(2030, 12, 31)).await, 0);
        assert!(matches!(
            cancel_time_off_request(&f.store, &me, r.id).await,
            Err(Error::Forbidden(_))
        ));
        let c = cancel_time_off_request(&f.store, &f.owner, r.id)
            .await
            .unwrap();
        assert_eq!(c.status, RequestStatus::Cancelled);
        assert_eq!(balance_on(&f, w, d(2030, 12, 31)).await, 960);
        let tag = format!("request:{}:cancel", r.id);
        let reversals: Vec<LedgerEntry> = time_off::ledger(&f.store, &f.owner, w, f.vacation)
            .await
            .unwrap()
            .into_iter()
            .filter(|e| e.reference.as_deref() == Some(tag.as_str()))
            .collect();
        assert_eq!(reversals.len(), 2);
        assert!(
            reversals
                .iter()
                .all(|e| e.kind == LedgerKind::Adjustment && e.minutes == 480)
        );
        assert!(matches!(
            cancel_time_off_request(&f.store, &f.owner, r.id).await,
            Err(Error::Conflict(_))
        ));
    }

    #[tokio::test]
    async fn calendar_shows_pending_and_approved_and_needs_a_team_permission() {
        let f = fixture().await;
        let at_hq = worker(&f, Some(f.location)).await;
        let elsewhere = worker(&f, None).await;
        grant(&f, at_hq, 960).await;
        grant(&f, elsewhere, 960).await;
        let a = pending(&f, at_hq, vec![part(d(2030, 7, 1), 60)]).await;
        let b = pending(&f, elsewhere, vec![part(d(2030, 7, 2), 60)]).await;
        let c = pending(&f, elsewhere, vec![part(d(2030, 7, 3), 60)]).await;
        approve_time_off_request(&f.store, &f.owner, b.id, approve_opts())
            .await
            .unwrap();
        deny_time_off_request(
            &f.store,
            &f.owner,
            c.id,
            DenyTimeOffRequest { note: "No".into() },
        )
        .await
        .unwrap();

        let ids = |rows: Vec<TimeOffRequest>| rows.into_iter().map(|r| r.id).collect::<Vec<_>>();
        let all = calendar(&f.store, &f.owner, d(2030, 7, 1), d(2030, 7, 31), None)
            .await
            .unwrap();
        assert_eq!(ids(all), vec![a.id, b.id]);
        let hq = calendar(
            &f.store,
            &f.owner,
            d(2030, 7, 1),
            d(2030, 7, 31),
            Some(f.location),
        )
        .await
        .unwrap();
        assert_eq!(ids(hq), vec![a.id]);
        let empty = calendar(&f.store, &f.owner, d(2030, 8, 1), d(2030, 8, 31), None)
            .await
            .unwrap();
        assert!(empty.is_empty());

        let accountant = actor_with(&f.store, &f.owner, &[AccessRole::Accountant]).await;
        assert!(
            calendar(&f.store, &accountant, d(2030, 7, 1), d(2030, 7, 31), None)
                .await
                .is_ok()
        );
        let me = self_actor(&f, at_hq, &[]).await;
        assert!(matches!(
            calendar(&f.store, &me, d(2030, 7, 1), d(2030, 7, 31), None).await,
            Err(Error::Forbidden(_))
        ));
        assert!(is_validation(
            &calendar(&f.store, &f.owner, d(2030, 7, 31), d(2030, 7, 1), None)
                .await
                .unwrap_err(),
            "to"
        ));
    }

    #[tokio::test]
    async fn reads_follow_self_or_approver_rules() {
        let f = fixture().await;
        let a = worker(&f, None).await;
        let b = worker(&f, None).await;
        grant(&f, a, 960).await;
        grant(&f, b, 960).await;
        let ra = pending(&f, a, vec![part(d(2030, 7, 1), 60)]).await;
        let rb = pending(&f, b, vec![part(d(2030, 7, 1), 60)]).await;
        let me = self_actor(&f, a, &[]).await;

        assert_eq!(
            get_time_off_request(&f.store, &me, ra.id).await.unwrap().id,
            ra.id
        );
        assert!(matches!(
            get_time_off_request(&f.store, &me, rb.id).await,
            Err(Error::Forbidden(_))
        ));
        assert_eq!(
            list_time_off_requests(&f.store, &me, Some(a), None)
                .await
                .unwrap()
                .len(),
            1
        );
        assert!(matches!(
            list_time_off_requests(&f.store, &me, None, None).await,
            Err(Error::Forbidden(_))
        ));
        assert!(matches!(
            list_time_off_requests(&f.store, &me, Some(b), None).await,
            Err(Error::Forbidden(_))
        ));
        let pend = list_time_off_requests(&f.store, &f.owner, None, Some(RequestStatus::Pending))
            .await
            .unwrap();
        assert_eq!(pend.len(), 2);
        let approved =
            list_time_off_requests(&f.store, &f.owner, None, Some(RequestStatus::Approved))
                .await
                .unwrap();
        assert!(approved.is_empty());
    }

    #[tokio::test]
    async fn approved_minutes_for_pay_runs_are_per_day_and_in_range() {
        let f = fixture().await;
        let w = worker(&f, None).await;
        grant(&f, w, 960).await;
        let a = pending(&f, w, vec![part(d(2030, 7, 1), 480)]).await;
        let b = pending(
            &f,
            w,
            vec![part(d(2030, 7, 10), 240), part(d(2030, 7, 11), 240)],
        )
        .await;
        for r in [&a, &b] {
            approve_time_off_request(&f.store, &f.owner, r.id, approve_opts())
                .await
                .unwrap();
        }
        let rows = approved_minutes_in_range(
            &f.store,
            f.owner.organization_id,
            w,
            d(2030, 7, 1),
            d(2030, 7, 10),
        )
        .await
        .unwrap();
        assert_eq!(
            rows,
            vec![
                (d(2030, 7, 1), f.vacation, 480, true),
                (d(2030, 7, 10), f.vacation, 240, true),
            ]
        );
    }
}
