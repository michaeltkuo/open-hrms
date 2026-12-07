//! Timesheets per pay period (WP-306, TIME-4, TIME-5). Rules live in `hrms_core::timesheets`.
//!
//! Reads: the worker themself, or `TimeRead`. Submit: the worker (signed in as a person) or `TimeManage`.
//! Comment: the worker or `TimeManage`. Approve, reject and bulk approval: `TimeManage`.
//!
//! A timesheet's pay period comes from WP-301 and its entries from WP-305. Approval does not lock entries;
//! `lock_in_tx` does, when a pay run (WP-404) locks the period.
//!
//! Reads never hold a pool connection while a write transaction is open (the in-memory test pool has a
//! single connection), so every service reads first, then opens the transaction.
use chrono::{DateTime, NaiveDate, Utc};
use hrms_core::auth::{Actor, Permission};
use hrms_core::ids::new_id;
use hrms_core::notifications::NewNotification;
use hrms_core::pay_periods::{PayPeriod, PeriodStatus};
use hrms_core::timesheets::*;
use hrms_core::{Error, FieldError, Result};
use serde_json::json;
use sqlx::SqliteConnection;
use uuid::Uuid;

use crate::Store;
use crate::audit;
use crate::db::{Tx, db_err, now};
use crate::notifications::{notify, notify_permission_holders};
use crate::pay_periods;
use crate::scopes;
use crate::time_entries;
use crate::webhooks::emit;

const ENTITY: &str = "timesheet";

const COLS: &str = "id, organization_id, worker_id, pay_period_id, status, submitted_at, approved_by, approved_at, locked_at, comments, created_at, updated_at";

#[derive(sqlx::FromRow)]
struct TimesheetRow {
    id: Uuid,
    organization_id: Uuid,
    worker_id: Uuid,
    pay_period_id: Uuid,
    status: String,
    submitted_at: Option<DateTime<Utc>>,
    approved_by: Option<Uuid>,
    approved_at: Option<DateTime<Utc>>,
    locked_at: Option<DateTime<Utc>>,
    comments: String,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl TryFrom<TimesheetRow> for Timesheet {
    type Error = Error;
    fn try_from(r: TimesheetRow) -> Result<Self> {
        Ok(Timesheet {
            id: r.id,
            organization_id: r.organization_id,
            worker_id: r.worker_id,
            pay_period_id: r.pay_period_id,
            status: TimesheetStatus::parse(&r.status)
                .ok_or_else(|| Error::internal(format!("unknown timesheet status {}", r.status)))?,
            submitted_at: r.submitted_at,
            approved_by: r.approved_by,
            approved_at: r.approved_at,
            locked_at: r.locked_at,
            comments: serde_json::from_str(&r.comments).map_err(Error::internal)?,
            created_at: r.created_at,
            updated_at: r.updated_at,
        })
    }
}

#[derive(sqlx::FromRow)]
struct PeriodRow {
    id: Uuid,
    organization_id: Uuid,
    schedule_id: Uuid,
    start_date: NaiveDate,
    end_date: NaiveDate,
    pay_date: NaiveDate,
    status: String,
    created_at: DateTime<Utc>,
}

impl TryFrom<PeriodRow> for PayPeriod {
    type Error = Error;
    fn try_from(r: PeriodRow) -> Result<Self> {
        Ok(PayPeriod {
            id: r.id,
            organization_id: r.organization_id,
            schedule_id: r.schedule_id,
            start_date: r.start_date,
            end_date: r.end_date,
            pay_date: r.pay_date,
            status: PeriodStatus::parse(&r.status)
                .ok_or_else(|| Error::internal(format!("unknown period status {}", r.status)))?,
            created_at: r.created_at,
        })
    }
}

fn invalid(field: &str, message: &str) -> Error {
    Error::Validation(vec![FieldError::new(field, message)])
}

fn no_worker() -> Error {
    Error::Forbidden("no worker record is linked to this user".into())
}

/// Reads: the worker themself, or `TimeRead`.
fn ensure_read(actor: &Actor, worker_id: Uuid) -> Result<()> {
    if actor.is_self(worker_id) {
        return Ok(());
    }
    actor.require(Permission::TimeRead)
}

/// Scope check for another worker's timesheet (PLT-2). Self and unscoped actors always pass.
async fn ensure_in_scope(store: &Store, actor: &Actor, worker_id: Uuid) -> Result<()> {
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    scopes::require_in_scope(&mut conn, actor, worker_id).await
}

/// Submission: the worker signed in as a person, or `TimeManage`.
fn ensure_submit(actor: &Actor, worker_id: Uuid) -> Result<()> {
    if actor.is_human() && actor.is_self(worker_id) {
        return Ok(());
    }
    actor.require(Permission::TimeManage)
}

/// Comments: the worker themself, or `TimeManage`.
fn ensure_comment(actor: &Actor, worker_id: Uuid) -> Result<()> {
    if actor.is_self(worker_id) {
        return Ok(());
    }
    actor.require(Permission::TimeManage)
}

async fn fetch(conn: &mut SqliteConnection, org: Uuid, id: Uuid) -> Result<Timesheet> {
    sqlx::query_as::<_, TimesheetRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {COLS} FROM timesheets WHERE organization_id = ? AND id = ?"
    )))
    .bind(org)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)?
    .ok_or(Error::NotFound(ENTITY))?
    .try_into()
}

async fn fetch_by_key(
    conn: &mut SqliteConnection,
    org: Uuid,
    worker_id: Uuid,
    period_id: Uuid,
) -> Result<Option<Timesheet>> {
    sqlx::query_as::<_, TimesheetRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {COLS} FROM timesheets WHERE organization_id = ? AND worker_id = ? AND pay_period_id = ?"
    )))
    .bind(org)
    .bind(worker_id)
    .bind(period_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)?
    .map(Timesheet::try_from)
    .transpose()
}

async fn load(store: &Store, org: Uuid, id: Uuid) -> Result<Timesheet> {
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    fetch(&mut conn, org, id).await
}

async fn load_period(conn: &mut SqliteConnection, org: Uuid, id: Uuid) -> Result<PayPeriod> {
    sqlx::query_as::<_, PeriodRow>(
        "SELECT id, organization_id, schedule_id, start_date, end_date, pay_date, status, created_at
         FROM pay_periods WHERE organization_id = ? AND id = ?",
    )
    .bind(org)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)?
    .ok_or(Error::NotFound("pay_period"))?
    .try_into()
}

/// The worker's pay schedule: the active schedule of their legal employer, first by name. 422 if none.
async fn worker_schedule(conn: &mut SqliteConnection, org: Uuid, worker_id: Uuid) -> Result<Uuid> {
    let employer: Uuid = sqlx::query_scalar(
        "SELECT legal_employer_id FROM workers WHERE organization_id = ? AND id = ?",
    )
    .bind(org)
    .bind(worker_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)?
    .ok_or(Error::NotFound("worker"))?;
    let schedule: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM pay_schedules
         WHERE organization_id = ? AND legal_employer_id = ? AND active = 1
         ORDER BY name LIMIT 1",
    )
    .bind(org)
    .bind(employer)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)?;
    schedule.ok_or_else(|| {
        invalid(
            "worker_id",
            "has no active pay schedule for their legal employer",
        )
    })
}

/// The entries, hours and exceptions of a timesheet's period.
async fn view(
    store: &Store,
    actor: &Actor,
    timesheet: Timesheet,
    period: PayPeriod,
) -> Result<TimesheetView> {
    let entries = time_entries::list_entries(
        store,
        actor,
        Some(timesheet.worker_id),
        period.start_date,
        period.end_date,
    )
    .await?;
    let totals = summarize(&entries);
    Ok(TimesheetView {
        timesheet,
        period,
        entries,
        days: totals.days,
        total: totals.total,
        weeks: totals.weeks,
        exceptions: totals.exceptions,
    })
}

/// Inserts a draft timesheet. A concurrent insert for the same worker and period wins; the loser
/// returns the winner's row.
async fn create(
    store: &Store,
    actor: &Actor,
    worker_id: Uuid,
    period: &PayPeriod,
) -> Result<Timesheet> {
    let t = now();
    let ts = Timesheet {
        id: new_id(),
        organization_id: actor.organization_id,
        worker_id,
        pay_period_id: period.id,
        status: TimesheetStatus::Draft,
        submitted_at: None,
        approved_by: None,
        approved_at: None,
        locked_at: None,
        comments: Vec::new(),
        created_at: t,
        updated_at: t,
    };
    let comments = serde_json::to_string(&ts.comments).map_err(Error::internal)?;
    let mut tx = store.begin().await?;
    let inserted = sqlx::query(sqlx::AssertSqlSafe(format!(
        "INSERT INTO timesheets ({COLS}) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT (worker_id, pay_period_id) DO NOTHING"
    )))
    .bind(ts.id)
    .bind(ts.organization_id)
    .bind(ts.worker_id)
    .bind(ts.pay_period_id)
    .bind(ts.status.as_str())
    .bind(ts.submitted_at)
    .bind(ts.approved_by)
    .bind(ts.approved_at)
    .bind(ts.locked_at)
    .bind(comments)
    .bind(ts.created_at)
    .bind(ts.updated_at)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?
    .rows_affected();
    if inserted == 1 {
        audit::record(
            &mut tx,
            actor,
            "create",
            ENTITY,
            ts.id,
            None::<&()>,
            Some(&ts),
        )
        .await?;
        tx.commit().await.map_err(db_err)?;
        return Ok(ts);
    }
    tx.commit().await.map_err(db_err)?;
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    fetch_by_key(&mut conn, actor.organization_id, worker_id, period.id)
        .await?
        .ok_or_else(|| Error::internal("timesheet missing after conflicting insert"))
}

/// The worker's timesheet for a pay period, created as a draft if it does not exist yet. The period
/// must belong to the worker's pay schedule (422 otherwise). Self or `TimeRead`.
pub async fn get_or_create(
    store: &Store,
    actor: &Actor,
    worker_id: Uuid,
    period_id: Uuid,
) -> Result<TimesheetView> {
    ensure_read(actor, worker_id)?;
    ensure_in_scope(store, actor, worker_id).await?;
    let org = actor.organization_id;
    let (existing, period) = {
        let mut conn = store.pool.acquire().await.map_err(db_err)?;
        let schedule = worker_schedule(&mut conn, org, worker_id).await?;
        let period = load_period(&mut conn, org, period_id).await?;
        if period.schedule_id != schedule {
            return Err(invalid(
                "pay_period_id",
                "is not on this worker's pay schedule",
            ));
        }
        (
            fetch_by_key(&mut conn, org, worker_id, period_id).await?,
            period,
        )
    };
    let timesheet = match existing {
        Some(t) => t,
        None => create(store, actor, worker_id, &period).await?,
    };
    view(store, actor, timesheet, period).await
}

/// The timesheet for the pay period containing today, for the signed-in person's worker. Creates the
/// period if the schedule has not generated it yet.
pub async fn current_for_me(store: &Store, actor: &Actor) -> Result<TimesheetView> {
    if !actor.is_human() {
        return Err(Error::Forbidden(
            "timesheets are for people, not agent tokens".into(),
        ));
    }
    let worker_id = actor.worker_id.ok_or_else(no_worker)?;
    let org = actor.organization_id;
    let schedule = {
        let mut conn = store.pool.acquire().await.map_err(db_err)?;
        worker_schedule(&mut conn, org, worker_id).await?
    };
    // Creating today's period is bookkeeping the worker's own request needs, not a PayManage action.
    // The period is created by the system actor, as WP-301 would for a scheduled `ensure_periods`.
    let today = now().date_naive();
    let period = pay_periods::period_for(store, &Actor::system(org), schedule, today).await?;
    get_or_create(store, actor, worker_id, period.id).await
}

/// Timesheets with optional filters, oldest first. `TimeRead` sees everyone; without it you see only
/// your own (and asking for another worker is Forbidden).
pub async fn list(store: &Store, actor: &Actor, filter: TimesheetFilter) -> Result<Vec<Timesheet>> {
    let worker_id = if actor.has(Permission::TimeRead) {
        filter.worker_id
    } else {
        let Some(me) = actor.worker_id else {
            return actor.require(Permission::TimeRead).map(|_| Vec::new());
        };
        if filter.worker_id.is_some_and(|w| w != me) {
            return actor.require(Permission::TimeRead).map(|_| Vec::new());
        }
        Some(me)
    };
    let status = filter.status.map(TimesheetStatus::as_str);
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    if let Some(w) = worker_id {
        scopes::require_in_scope(&mut conn, actor, w).await?;
    }
    let scope = scopes::with_self(scopes::worker_scope(&mut conn, actor).await?, actor);
    let (scope_sql, scope_ids) = scopes::scope_clause("worker_id", &scope);
    let mut query = sqlx::query_as::<_, TimesheetRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {COLS} FROM timesheets
         WHERE organization_id = ?
           AND (? IS NULL OR pay_period_id = ?)
           AND (? IS NULL OR status = ?)
           AND (? IS NULL OR worker_id = ?){scope_sql}
         ORDER BY created_at, id"
    )))
    .bind(actor.organization_id)
    .bind(filter.period_id)
    .bind(filter.period_id)
    .bind(status)
    .bind(status)
    .bind(worker_id)
    .bind(worker_id);
    for id in &scope_ids {
        query = query.bind(*id);
    }
    let rows = query.fetch_all(&mut *conn).await.map_err(db_err)?;
    rows.into_iter().map(Timesheet::try_from).collect()
}

/// What a write changes, besides the timesheet itself.
struct Change<'a> {
    /// Audit action name, e.g. "submit".
    action: &'a str,
    /// Webhook event to emit, e.g. "timesheet.submitted".
    event: Option<&'a str>,
    /// Tell the holders of `TimeManage` in-app (submission only).
    notify_managers: bool,
    /// Submission only: refuse while the worker has an open entry on or before this date.
    open_entries_until: Option<NaiveDate>,
    /// Tell the worker in-app (their user, if they have one): (kind, title, body).
    worker_notice: Option<(&'a str, &'a str, String)>,
}

/// The active user linked to a worker, if any. Used for in-app notices to the worker.
async fn worker_user_id(
    conn: &mut SqliteConnection,
    org: Uuid,
    worker_id: Uuid,
) -> Result<Option<Uuid>> {
    sqlx::query_scalar(
        "SELECT id FROM users WHERE organization_id = ? AND worker_id = ? AND active = 1 LIMIT 1",
    )
    .bind(org)
    .bind(worker_id)
    .fetch_optional(conn)
    .await
    .map_err(db_err)
}

/// Saves a change in one transaction, guarded by the status it started from, with audit and events.
async fn commit(
    store: &Store,
    actor: &Actor,
    before: &Timesheet,
    after: &Timesheet,
    change: Change<'_>,
) -> Result<Timesheet> {
    let org = actor.organization_id;
    let comments = serde_json::to_string(&after.comments).map_err(Error::internal)?;
    let mut tx = store.begin().await?;
    if let Some(until) = change.open_entries_until {
        let open: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM time_entries
             WHERE organization_id = ? AND worker_id = ? AND clock_out IS NULL AND voided = 0
               AND work_date <= ?",
        )
        .bind(org)
        .bind(after.worker_id)
        .bind(until)
        .fetch_one(&mut *tx)
        .await
        .map_err(db_err)?;
        if open > 0 {
            return Err(Error::Validation(vec![FieldError::new(
                "entries",
                "has an open entry; clock out before submitting",
            )]));
        }
    }
    let changed = sqlx::query(
        "UPDATE timesheets
         SET status = ?, submitted_at = ?, approved_by = ?, approved_at = ?, locked_at = ?,
             comments = ?, updated_at = ?
         WHERE organization_id = ? AND id = ? AND status = ?",
    )
    .bind(after.status.as_str())
    .bind(after.submitted_at)
    .bind(after.approved_by)
    .bind(after.approved_at)
    .bind(after.locked_at)
    .bind(comments)
    .bind(after.updated_at)
    .bind(org)
    .bind(after.id)
    .bind(before.status.as_str())
    .execute(&mut *tx)
    .await
    .map_err(db_err)?
    .rows_affected();
    if changed != 1 {
        return Err(Error::Conflict(
            "the timesheet changed; reload it and try again".into(),
        ));
    }
    audit::record(
        &mut tx,
        actor,
        change.action,
        ENTITY,
        after.id,
        Some(before),
        Some(after),
    )
    .await?;
    if let Some(event) = change.event {
        emit(
            &mut tx,
            org,
            event,
            json!({
                "id": after.id,
                "worker_id": after.worker_id,
                "pay_period_id": after.pay_period_id,
                "status": after.status.as_str(),
            }),
        )
        .await?;
    }
    if let Some((kind, title, body)) = change.worker_notice
        && let Some(user_id) = worker_user_id(&mut tx, org, after.worker_id).await?
    {
        notify(
            &mut tx,
            NewNotification {
                organization_id: org,
                user_id: Some(user_id),
                email_to: None,
                kind: kind.into(),
                title: title.into(),
                body,
                link: Some("/me/timesheet".into()),
            },
        )
        .await?;
    }
    if change.notify_managers {
        notify_permission_holders(
            &mut tx,
            org,
            Permission::TimeManage,
            "timesheet.submitted",
            "Timesheet submitted",
            "A timesheet is waiting for approval.",
            None,
        )
        .await?;
    }
    tx.commit().await.map_err(db_err)?;
    Ok(after.clone())
}

/// Submits a draft. Refused (422) while the worker has an open entry on or before the period's end.
pub async fn submit(store: &Store, actor: &Actor, id: Uuid) -> Result<Timesheet> {
    let org = actor.organization_id;
    let before = load(store, org, id).await?;
    ensure_submit(actor, before.worker_id)?;
    ensure_in_scope(store, actor, before.worker_id).await?;
    let status = next_status(before.status, Action::Submit)?;
    let period_end = {
        let mut conn = store.pool.acquire().await.map_err(db_err)?;
        load_period(&mut conn, org, before.pay_period_id)
            .await?
            .end_date
    };
    let t = now();
    let mut after = before.clone();
    after.status = status;
    after.submitted_at = Some(t);
    after.updated_at = t;
    commit(
        store,
        actor,
        &before,
        &after,
        Change {
            action: "submit",
            event: Some("timesheet.submitted"),
            notify_managers: true,
            open_entries_until: Some(period_end),
            worker_notice: None,
        },
    )
    .await
}

/// Approves a submitted timesheet. `TimeManage`.
pub async fn approve(store: &Store, actor: &Actor, id: Uuid) -> Result<Timesheet> {
    actor.require(Permission::TimeManage)?;
    let before = load(store, actor.organization_id, id).await?;
    if actor.is_self(before.worker_id) {
        return Err(Error::Forbidden(
            "you cannot approve your own timesheet".into(),
        ));
    }
    ensure_in_scope(store, actor, before.worker_id).await?;
    let status = next_status(before.status, Action::Approve)?;
    let t = now();
    let mut after = before.clone();
    after.status = status;
    after.approved_by = Some(actor.user_id);
    after.approved_at = Some(t);
    after.updated_at = t;
    commit(
        store,
        actor,
        &before,
        &after,
        Change {
            action: "approve",
            event: Some("timesheet.approved"),
            notify_managers: false,
            open_entries_until: None,
            worker_notice: Some((
                "timesheet.approved",
                "Timesheet approved",
                "Your timesheet was approved.".into(),
            )),
        },
    )
    .await
}

/// Sends a submitted or approved timesheet back to draft with a required note. `TimeManage`.
pub async fn reject(store: &Store, actor: &Actor, id: Uuid, text: &str) -> Result<Timesheet> {
    actor.require(Permission::TimeManage)?;
    let text = validate_comment(&CommentInput {
        text: text.to_string(),
    })?;
    let before = load(store, actor.organization_id, id).await?;
    if actor.is_self(before.worker_id) {
        return Err(Error::Forbidden(
            "you cannot reject your own timesheet".into(),
        ));
    }
    ensure_in_scope(store, actor, before.worker_id).await?;
    let status = next_status(before.status, Action::Reject)?;
    let t = now();
    let mut after = before.clone();
    after.status = status;
    after.approved_by = None;
    after.approved_at = None;
    after.comments.push(Comment {
        author: actor.user_id,
        text,
        at: t,
    });
    after.updated_at = t;
    commit(
        store,
        actor,
        &before,
        &after,
        Change {
            action: "reject",
            event: None,
            notify_managers: false,
            open_entries_until: None,
            worker_notice: Some((
                "timesheet.rejected",
                "Timesheet sent back",
                format!(
                    "Your timesheet was sent back to draft: {}",
                    after
                        .comments
                        .last()
                        .map(|c| c.text.as_str())
                        .unwrap_or_default()
                ),
            )),
        },
    )
    .await
}

/// Adds a note to a timesheet, in any status. The worker or `TimeManage`.
pub async fn comment(store: &Store, actor: &Actor, id: Uuid, text: &str) -> Result<Timesheet> {
    let before = load(store, actor.organization_id, id).await?;
    ensure_comment(actor, before.worker_id)?;
    ensure_in_scope(store, actor, before.worker_id).await?;
    let text = validate_comment(&CommentInput {
        text: text.to_string(),
    })?;
    let t = now();
    let mut after = before.clone();
    after.comments.push(Comment {
        author: actor.user_id,
        text,
        at: t,
    });
    after.updated_at = t;
    commit(
        store,
        actor,
        &before,
        &after,
        Change {
            action: "comment",
            event: None,
            notify_managers: false,
            open_entries_until: None,
            worker_notice: None,
        },
    )
    .await
}

/// Approves each id on its own. One failure does not stop the others. `TimeManage` for the whole call.
pub async fn bulk_approve(store: &Store, actor: &Actor, ids: &[Uuid]) -> Result<Vec<BulkResult>> {
    actor.require(Permission::TimeManage)?;
    validate_bulk_approve(&BulkApproveInput { ids: ids.to_vec() })?;
    let mut results = Vec::with_capacity(ids.len());
    for &id in ids {
        results.push(match approve(store, actor, id).await {
            Ok(_) => BulkResult {
                id,
                ok: true,
                error: None,
            },
            Err(e) => BulkResult {
                id,
                ok: false,
                error: Some(match e {
                    Error::Conflict(m) => m,
                    other => other.to_string(),
                }),
            },
        });
    }
    Ok(results)
}

/// Locks approved timesheets and every entry their worker has in the period, inside the caller's
/// transaction. Used by pay runs (WP-404), which have already checked their own permissions. Each id
/// must be approved (Conflict otherwise). Unlock is not supported in v0.3.
pub async fn lock_in_tx(tx: &mut Tx, actor: &Actor, ids: &[Uuid]) -> Result<()> {
    let org = actor.organization_id;
    for &id in ids {
        let before = fetch(tx, org, id).await?;
        let status = next_status(before.status, Action::Lock)?;
        let t = now();
        let mut after = before.clone();
        after.status = status;
        after.locked_at = Some(t);
        after.updated_at = t;
        let changed = sqlx::query(
            "UPDATE timesheets SET status = ?, locked_at = ?, updated_at = ?
             WHERE organization_id = ? AND id = ? AND status = ?",
        )
        .bind(after.status.as_str())
        .bind(after.locked_at)
        .bind(after.updated_at)
        .bind(org)
        .bind(id)
        .bind(before.status.as_str())
        .execute(&mut **tx)
        .await
        .map_err(db_err)?
        .rows_affected();
        if changed != 1 {
            return Err(Error::Conflict(
                "the timesheet changed; reload it and try again".into(),
            ));
        }
        audit::record(tx, actor, "lock", ENTITY, id, Some(&before), Some(&after)).await?;
        let period = load_period(tx, org, before.pay_period_id).await?;
        let entry_ids: Vec<Uuid> = sqlx::query_scalar(
            "SELECT id FROM time_entries
             WHERE organization_id = ? AND worker_id = ? AND work_date >= ? AND work_date <= ?",
        )
        .bind(org)
        .bind(before.worker_id)
        .bind(period.start_date)
        .bind(period.end_date)
        .fetch_all(&mut **tx)
        .await
        .map_err(db_err)?;
        time_entries::set_locked_in_tx(tx, org, &entry_ids, true).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agreements::create_agreement;
    use crate::organization::{create_legal_employer, create_work_location};
    use crate::pay_periods::create_pay_schedule;
    use crate::roles::create_job_role;
    use crate::testing::{actor_with, bootstrap, setup};
    use crate::time_entries::{clock_in, clock_out, create_entry, get_entry};
    use crate::users::{NewUser, authenticate, create_token, create_user};
    use crate::workers::create_worker;
    use chrono::TimeZone;
    use hrms_core::agreements::{NewAgreement, PayBasis, PayLineInput};
    use hrms_core::auth::{AccessRole, ActorType};
    use hrms_core::money::Cents;
    use hrms_core::organization::{Address, NewLegalEmployer, NewWorkLocation};
    use hrms_core::pay_periods::{Frequency, NewPaySchedule};
    use hrms_core::roles::{Eeo1Category, NewJobRole, PayBasis as RolePayBasis, WorkerEligibility};
    use hrms_core::time::Minutes;
    use hrms_core::time_entries::{ClockIn, NewTimeEntry};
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

    struct Fixture {
        worker: Uuid,
        role: Uuid,
        schedule: Uuid,
        employee: Actor,
    }

    async fn make_employer(store: &Store, owner: &Actor, name: &str) -> Uuid {
        create_legal_employer(
            store,
            owner,
            NewLegalEmployer {
                name: name.into(),
                ein: None,
                address: addr(),
            },
        )
        .await
        .unwrap()
        .id
    }

    async fn make_worker(
        store: &Store,
        owner: &Actor,
        employer: Uuid,
        location: Uuid,
        first: &str,
    ) -> Uuid {
        create_worker(
            store,
            owner,
            NewWorker {
                legal_first_name: first.into(),
                legal_middle_name: None,
                legal_last_name: "Lovelace".into(),
                preferred_name: None,
                email: None,
                phone: None,
                address: None,
                custom_fields: Default::default(),
                worker_type: WorkerType::Employee,
                status: WorkerStatus::Candidate,
                legal_employer_id: employer,
                home_location_id: Some(location),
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

    /// An employer with an Eastern location, a semi-monthly pay schedule, a worker with an hourly
    /// agreement, and a signed-in person linked to that worker.
    async fn fixture(store: &Store, owner: &Actor) -> Fixture {
        let employer = make_employer(store, owner, "Studio LLC").await;
        let location = create_work_location(
            store,
            owner,
            NewWorkLocation {
                legal_employer_id: employer,
                name: "HQ".into(),
                address: addr(),
                time_zone: "America/New_York".into(),
            },
        )
        .await
        .unwrap()
        .id;
        let worker = make_worker(store, owner, employer, location, "Ada").await;
        let role = create_job_role(
            store,
            owner,
            NewJobRole {
                name: "Second Shooter".into(),
                description: None,
                default_pay_basis: RolePayBasis::Hourly,
                default_rate: None,
                eligibility: WorkerEligibility::Both,
                workers_comp_code: None,
                eeo1_category: Some(Eeo1Category::Professionals),
                flsa_exempt_eligible: None,
            },
        )
        .await
        .unwrap()
        .id;
        create_agreement(
            store,
            owner,
            worker,
            NewAgreement {
                effective_date: d(2026, 1, 1),
                lines: vec![PayLineInput {
                    role_id: Some(role),
                    basis: PayBasis::Hourly,
                    amount: Cents(2500),
                    unit_label: None,
                    commission_bps: None,
                    commission_base: None,
                    draw: None,
                    overtime_eligible: true,
                    description: None,
                }],
                notes: None,
            },
        )
        .await
        .unwrap();
        let schedule = create_pay_schedule(
            store,
            owner,
            NewPaySchedule {
                legal_employer_id: employer,
                name: "Semi-monthly".into(),
                frequency: Frequency::SemiMonthly,
                anchor_start: d(2026, 1, 1),
                pay_day_offset_days: 5,
            },
        )
        .await
        .unwrap()
        .id;
        let employee = worker_actor(store, owner, worker).await;
        Fixture {
            worker,
            role,
            schedule,
            employee,
        }
    }

    /// A user linked to `worker` with the Employee role, signed in as a person.
    async fn worker_actor(store: &Store, owner: &Actor, worker: Uuid) -> Actor {
        let u = create_user(
            store,
            owner,
            NewUser {
                email: format!("{}@test.dev", new_id()),
                display_name: "Worker".into(),
                password: None,
                roles: vec![AccessRole::Employee],
                worker_id: Some(worker),
            },
        )
        .await
        .unwrap();
        let t = create_token(store, owner, u.id, "test", ActorType::User)
            .await
            .unwrap();
        authenticate(store, &t).await.unwrap()
    }

    /// A manual entry from UTC `from` to `to` for the worker (work date is the location's local date).
    async fn manual(
        store: &Store,
        owner: &Actor,
        f: &Fixture,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
    ) {
        create_entry(
            store,
            owner,
            NewTimeEntry {
                worker_id: f.worker,
                role_id: f.role,
                location_id: None,
                shift_id: None,
                clock_in: from,
                clock_out: to,
                breaks: vec![],
                notes: None,
                reason: "Phone clock was dead".into(),
            },
        )
        .await
        .unwrap();
    }

    fn utc(y: i32, m: u32, day: u32, h: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(y, m, day, h, 0, 0).unwrap()
    }

    #[tokio::test]
    async fn totals_by_day_and_week_across_a_period_boundary() {
        let (store, owner) = setup().await;
        let f = fixture(&store, &owner).await;
        // Sun 2026-03-15 is the start of a workweek that runs into the second period (16th to end).
        // 13:00 UTC is 09:00 Eastern (daylight time).
        manual(
            &store,
            &owner,
            &f,
            utc(2026, 3, 15, 13),
            utc(2026, 3, 15, 21),
        )
        .await; // 8h
        manual(
            &store,
            &owner,
            &f,
            utc(2026, 3, 16, 13),
            utc(2026, 3, 16, 17),
        )
        .await; // 4h

        let p1 = pay_periods::period_for(&store, &owner, f.schedule, d(2026, 3, 5))
            .await
            .unwrap();
        let p2 = pay_periods::period_for(&store, &owner, f.schedule, d(2026, 3, 20))
            .await
            .unwrap();
        assert_eq!(
            (p1.start_date, p1.end_date),
            (d(2026, 3, 1), d(2026, 3, 15))
        );
        assert_eq!(
            (p2.start_date, p2.end_date),
            (d(2026, 3, 16), d(2026, 3, 31))
        );

        let v1 = get_or_create(&store, &owner, f.worker, p1.id)
            .await
            .unwrap();
        assert_eq!(v1.total, Minutes(480));
        assert_eq!(v1.days, vec![(d(2026, 3, 15), Minutes(480))]);
        assert_eq!(v1.weeks, vec![(d(2026, 3, 15), Minutes(480))]);
        assert_eq!(v1.entries.len(), 1);
        assert_eq!(v1.timesheet.status, TimesheetStatus::Draft);

        let v2 = get_or_create(&store, &owner, f.worker, p2.id)
            .await
            .unwrap();
        assert_eq!(v2.total, Minutes(240));
        assert_eq!(v2.days, vec![(d(2026, 3, 16), Minutes(240))]);
        assert_eq!(v2.weeks, vec![(d(2026, 3, 15), Minutes(240))]);

        // Idempotent: the second call returns the same timesheet.
        let again = get_or_create(&store, &owner, f.worker, p1.id)
            .await
            .unwrap();
        assert_eq!(again.timesheet.id, v1.timesheet.id);

        let listed = list(
            &store,
            &owner,
            TimesheetFilter {
                period_id: Some(p2.id),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, v2.timesheet.id);
    }

    #[tokio::test]
    async fn submit_needs_closed_entries_and_only_the_worker_or_a_manager() {
        let (store, owner) = setup().await;
        let f = fixture(&store, &owner).await;
        let other = actor_with(&store, &owner, &[AccessRole::Employee]).await;

        // The current period contains today, so an entry clocked in now is on or before its end.
        let view = current_for_me(&store, &f.employee).await.unwrap();
        assert!(view.period.start_date <= now().date_naive());
        assert!(view.period.end_date >= now().date_naive());
        let id = view.timesheet.id;

        clock_in(
            &store,
            &f.employee,
            ClockIn {
                role_id: f.role,
                shift_id: None,
                location_id: None,
            },
        )
        .await
        .unwrap();
        assert!(matches!(
            submit(&store, &f.employee, id).await,
            Err(Error::Validation(_))
        ));
        clock_out(&store, &f.employee).await.unwrap();

        // Someone else with no time permissions cannot submit or comment.
        assert!(matches!(
            submit(&store, &other, id).await,
            Err(Error::Forbidden(_))
        ));
        assert!(matches!(
            comment(&store, &other, id, "hi").await,
            Err(Error::Forbidden(_))
        ));

        let submitted = submit(&store, &f.employee, id).await.unwrap();
        assert_eq!(submitted.status, TimesheetStatus::Submitted);
        assert!(submitted.submitted_at.is_some());
        assert!(matches!(
            submit(&store, &f.employee, id).await,
            Err(Error::Conflict(_))
        ));

        // A worker cannot approve their own timesheet, and cannot see another worker's.
        assert!(matches!(
            approve(&store, &f.employee, id).await,
            Err(Error::Forbidden(_))
        ));
        assert!(matches!(
            list(
                &store,
                &f.employee,
                TimesheetFilter {
                    worker_id: Some(Uuid::now_v7()),
                    ..Default::default()
                }
            )
            .await,
            Err(Error::Forbidden(_))
        ));
        let mine = list(&store, &f.employee, TimesheetFilter::default())
            .await
            .unwrap();
        assert_eq!(mine.len(), 1);
    }

    #[tokio::test]
    async fn approve_reject_needs_a_comment_and_bulk_reports_each_id() {
        let (store, owner) = setup().await;
        let f = fixture(&store, &owner).await;
        let p = pay_periods::period_for(&store, &owner, f.schedule, d(2026, 3, 5))
            .await
            .unwrap();
        let first = get_or_create(&store, &owner, f.worker, p.id)
            .await
            .unwrap()
            .timesheet
            .id;
        let p2 = pay_periods::period_for(&store, &owner, f.schedule, d(2026, 3, 20))
            .await
            .unwrap();
        let second = get_or_create(&store, &owner, f.worker, p2.id)
            .await
            .unwrap()
            .timesheet
            .id;
        submit(&store, &owner, first).await.unwrap();

        let approved = approve(&store, &owner, first).await.unwrap();
        assert_eq!(approved.status, TimesheetStatus::Approved);
        assert_eq!(approved.approved_by, Some(owner.user_id));
        assert!(approved.approved_at.is_some());

        assert!(matches!(
            reject(&store, &owner, first, "   ").await,
            Err(Error::Validation(_))
        ));
        let back = reject(&store, &owner, first, "Friday hours are wrong")
            .await
            .unwrap();
        assert_eq!(back.status, TimesheetStatus::Draft);
        assert_eq!(back.approved_by, None);
        assert_eq!(back.comments.len(), 1);
        assert_eq!(back.comments[0].text, "Friday hours are wrong");
        assert_eq!(back.comments[0].author, owner.user_id);

        // Bulk: the first is in draft again (fails), the second is submitted (succeeds).
        submit(&store, &owner, first).await.unwrap();
        submit(&store, &owner, second).await.unwrap();
        let missing = Uuid::now_v7();
        let results = bulk_approve(&store, &owner, &[second, missing, first])
            .await
            .unwrap();
        assert_eq!(results.len(), 3);
        assert!(results[0].ok);
        assert!(!results[1].ok && results[1].error.is_some());
        assert!(results[2].ok);

        // Draft cannot be approved or rejected.
        let p3 = pay_periods::period_for(&store, &owner, f.schedule, d(2026, 4, 5))
            .await
            .unwrap();
        let draft = get_or_create(&store, &owner, f.worker, p3.id)
            .await
            .unwrap()
            .timesheet
            .id;
        assert!(matches!(
            approve(&store, &owner, draft).await,
            Err(Error::Conflict(_))
        ));
        assert!(matches!(
            reject(&store, &owner, draft, "nope").await,
            Err(Error::Conflict(_))
        ));

        // Bulk needs TimeManage for the whole call.
        let employee = f.employee.clone();
        assert!(matches!(
            bulk_approve(&store, &employee, &[first]).await,
            Err(Error::Forbidden(_))
        ));
        assert!(matches!(
            bulk_approve(&store, &owner, &[]).await,
            Err(Error::Validation(_))
        ));
    }

    #[tokio::test]
    async fn cannot_approve_or_reject_your_own_timesheet() {
        let (store, owner) = setup().await;
        let f = fixture(&store, &owner).await;
        // The worker's own user, also holding the manager role: TimeManage, but still the worker.
        let mut me = f.employee.clone();
        me.roles.push(AccessRole::Manager);
        let p = pay_periods::period_for(&store, &owner, f.schedule, d(2026, 3, 5))
            .await
            .unwrap();
        let ts = get_or_create(&store, &owner, f.worker, p.id)
            .await
            .unwrap()
            .timesheet
            .id;
        submit(&store, &me, ts).await.unwrap();
        assert!(matches!(
            approve(&store, &me, ts).await,
            Err(Error::Forbidden(m)) if m == "you cannot approve your own timesheet"
        ));
        assert!(matches!(
            reject(&store, &me, ts, "Recheck").await,
            Err(Error::Forbidden(m)) if m == "you cannot reject your own timesheet"
        ));
        // Another manager can approve it; the refused attempts changed nothing.
        let ok = approve(&store, &owner, ts).await.unwrap();
        assert_eq!(ok.status, TimesheetStatus::Approved);
    }

    #[tokio::test]
    async fn approve_and_reject_notify_the_worker() {
        let (store, owner) = setup().await;
        let f = fixture(&store, &owner).await;
        // The fixture's employee is the user linked to the worker.
        let worker = f.employee.clone();
        let p = pay_periods::period_for(&store, &owner, f.schedule, d(2026, 3, 5))
            .await
            .unwrap();
        let ts = get_or_create(&store, &owner, f.worker, p.id)
            .await
            .unwrap()
            .timesheet
            .id;
        submit(&store, &worker, ts).await.unwrap();
        approve(&store, &owner, ts).await.unwrap();
        reject(&store, &owner, ts, "Friday hours are wrong")
            .await
            .unwrap();

        let rows: Vec<(String, Option<String>)> = sqlx::query_as(
            "SELECT kind, link FROM notifications WHERE user_id = ? ORDER BY created_at",
        )
        .bind(worker.user_id)
        .fetch_all(&store.pool)
        .await
        .unwrap();
        let kinds: Vec<&str> = rows.iter().map(|r| r.0.as_str()).collect();
        assert_eq!(kinds, ["timesheet.approved", "timesheet.rejected"]);
        assert!(rows.iter().all(|r| r.1.as_deref() == Some("/me/timesheet")));
    }

    #[tokio::test]
    async fn lock_locks_entries_and_comments_still_work() {
        let (store, owner) = setup().await;
        let f = fixture(&store, &owner).await;
        manual(
            &store,
            &owner,
            &f,
            utc(2026, 3, 10, 13),
            utc(2026, 3, 10, 17),
        )
        .await;
        let p = pay_periods::period_for(&store, &owner, f.schedule, d(2026, 3, 5))
            .await
            .unwrap();
        let view = get_or_create(&store, &owner, f.worker, p.id).await.unwrap();
        let entry = view.entries[0].entry.id;
        let id = view.timesheet.id;
        assert!(!view.entries[0].entry.locked);

        submit(&store, &owner, id).await.unwrap();
        approve(&store, &owner, id).await.unwrap();
        // Approval alone does not lock entries.
        assert!(!get_entry(&store, &owner, entry).await.unwrap().locked);

        let mut tx = store.begin().await.unwrap();
        lock_in_tx(&mut tx, &owner, &[id]).await.unwrap();
        tx.commit().await.unwrap();

        assert!(get_entry(&store, &owner, entry).await.unwrap().locked);
        let locked = list(
            &store,
            &owner,
            TimesheetFilter {
                status: Some(TimesheetStatus::Locked),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(locked.len(), 1);
        assert!(locked[0].locked_at.is_some());

        assert!(matches!(
            reject(&store, &owner, id, "too late").await,
            Err(Error::Conflict(_))
        ));
        let noted = comment(&store, &owner, id, "Paid out in April")
            .await
            .unwrap();
        assert_eq!(noted.comments.len(), 1);
        assert_eq!(noted.status, TimesheetStatus::Locked);

        // Locking needs an approved timesheet.
        let p2 = pay_periods::period_for(&store, &owner, f.schedule, d(2026, 3, 20))
            .await
            .unwrap();
        let draft = get_or_create(&store, &owner, f.worker, p2.id)
            .await
            .unwrap()
            .timesheet
            .id;
        let mut tx = store.begin().await.unwrap();
        assert!(matches!(
            lock_in_tx(&mut tx, &owner, &[draft]).await,
            Err(Error::Conflict(_))
        ));
    }

    #[tokio::test]
    async fn comments_are_kept_in_order_and_need_text() {
        let (store, owner) = setup().await;
        let f = fixture(&store, &owner).await;
        let p = pay_periods::period_for(&store, &owner, f.schedule, d(2026, 3, 5))
            .await
            .unwrap();
        let id = get_or_create(&store, &owner, f.worker, p.id)
            .await
            .unwrap()
            .timesheet
            .id;
        comment(&store, &f.employee, id, "  First  ").await.unwrap();
        let t = comment(&store, &owner, id, "Second").await.unwrap();
        let texts: Vec<&str> = t.comments.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(texts, vec!["First", "Second"]);
        assert!(matches!(
            comment(&store, &owner, id, "").await,
            Err(Error::Validation(_))
        ));
    }

    #[tokio::test]
    async fn missing_schedule_is_422_and_other_orgs_are_invisible() {
        let (store, owner) = setup().await;
        let f = fixture(&store, &owner).await;
        let other_employer = make_employer(&store, &owner, "No Schedule LLC").await;
        let other_location = create_work_location(
            &store,
            &owner,
            NewWorkLocation {
                legal_employer_id: other_employer,
                name: "Annex".into(),
                address: addr(),
                time_zone: "America/New_York".into(),
            },
        )
        .await
        .unwrap()
        .id;
        let bare = make_worker(&store, &owner, other_employer, other_location, "Bare").await;
        assert!(matches!(
            get_or_create(&store, &owner, bare, Uuid::now_v7()).await,
            Err(Error::Validation(_))
        ));

        let p = pay_periods::period_for(&store, &owner, f.schedule, d(2026, 3, 5))
            .await
            .unwrap();
        let id = get_or_create(&store, &owner, f.worker, p.id)
            .await
            .unwrap()
            .timesheet
            .id;

        // Another organization sees nothing.
        let b = bootstrap(&store).await;
        let stranger = authenticate(&store, &b.token).await.unwrap();
        assert!(matches!(
            get_or_create(&store, &stranger, f.worker, p.id).await,
            Err(Error::NotFound(_))
        ));
        assert!(matches!(
            submit(&store, &stranger, id).await,
            Err(Error::NotFound(_))
        ));
        assert!(
            list(&store, &stranger, TimesheetFilter::default())
                .await
                .unwrap()
                .is_empty()
        );
        // Not a worker: no timesheet of their own.
        assert!(matches!(
            current_for_me(&store, &owner).await,
            Err(Error::Forbidden(_))
        ));
    }
}
