//! Personnel actions (WP-104): request → approve/reject/cancel → apply. Follows the shape of `organization.rs`.
//!
//! Applying an action calls `workers::apply_employment_change` in the same transaction as the status
//! update and the audit entry. `today` is a parameter so the due-date rule is testable.
use chrono::{DateTime, NaiveDate, Utc};
use hrms_core::auth::{AccessRole, Actor, Permission};
use hrms_core::ids::new_id;
use hrms_core::personnel_actions::*;
use hrms_core::workers::{EmploymentChange, WorkerStatus};
use hrms_core::{Error, FieldError, Result};
use sqlx::sqlite::SqliteConnection;
use uuid::Uuid;

use crate::Store;
use crate::audit;
use crate::db::{Page, Tx, db_err, now};
use crate::scopes;
use crate::workers::{apply_employment_change, preview_employment_change};

const ACTION: &str = "personnel_action";
const WORKER: &str = "worker";

#[derive(sqlx::FromRow)]
struct ActionRow {
    id: Uuid,
    organization_id: Uuid,
    worker_id: Uuid,
    action_type: String,
    effective_date: NaiveDate,
    reason_code: String,
    notes: Option<String>,
    change: String,
    status: String,
    requested_by: Uuid,
    approved_by: Option<Uuid>,
    decided_at: Option<DateTime<Utc>>,
    applied_at: Option<DateTime<Utc>>,
    decision_note: Option<String>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

fn bad_value(field: &str, value: &str) -> Error {
    Error::internal(format!("bad {field} in database: {value}"))
}

impl TryFrom<ActionRow> for PersonnelAction {
    type Error = Error;

    fn try_from(r: ActionRow) -> Result<Self> {
        Ok(PersonnelAction {
            id: r.id,
            organization_id: r.organization_id,
            worker_id: r.worker_id,
            action_type: ActionType::parse(&r.action_type)
                .ok_or_else(|| bad_value("action_type", &r.action_type))?,
            effective_date: r.effective_date,
            reason_code: r.reason_code,
            notes: r.notes,
            change: serde_json::from_str(&r.change).map_err(Error::internal)?,
            status: ActionStatus::parse(&r.status).ok_or_else(|| bad_value("status", &r.status))?,
            requested_by: r.requested_by,
            approved_by: r.approved_by,
            decided_at: r.decided_at,
            applied_at: r.applied_at,
            decision_note: r.decision_note,
            created_at: r.created_at,
            updated_at: r.updated_at,
        })
    }
}

const ACTION_COLS: &str = "id, organization_id, worker_id, action_type, effective_date, reason_code, notes, change, status, requested_by, approved_by, decided_at, applied_at, decision_note, created_at, updated_at";

/// Result of `apply_due_actions`: which approved actions were applied, and which failed (with the reason).
/// A failed action stays `Approved`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ApplyReport {
    pub applied: Vec<Uuid>,
    pub failed: Vec<(Uuid, String)>,
}

/// Reads one action inside the organization. `NotFound` when absent or in another organization.
async fn load_action(conn: &mut SqliteConnection, org: Uuid, id: Uuid) -> Result<PersonnelAction> {
    sqlx::query_as::<_, ActionRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {ACTION_COLS} FROM personnel_actions WHERE organization_id = ? AND id = ?"
    )))
    .bind(org)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)?
    .map(PersonnelAction::try_from)
    .transpose()?
    .ok_or(Error::NotFound(ACTION))
}

/// The worker's current status, for the state preconditions (WP-112). `NotFound` when the worker is absent
/// or in another organization.
async fn worker_status(
    conn: &mut SqliteConnection,
    org: Uuid,
    worker_id: Uuid,
) -> Result<WorkerStatus> {
    let status: Option<String> =
        sqlx::query_scalar("SELECT status FROM workers WHERE organization_id = ? AND id = ?")
            .bind(org)
            .bind(worker_id)
            .fetch_optional(&mut *conn)
            .await
            .map_err(db_err)?;
    let status = status.ok_or(Error::NotFound(WORKER))?;
    WorkerStatus::parse(&status)
        .ok_or_else(|| Error::internal(format!("unknown worker status in database: {status}")))
}

async fn insert_action(tx: &mut Tx, a: &PersonnelAction) -> Result<()> {
    let change = serde_json::to_string(&a.change).map_err(Error::internal)?;
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "INSERT INTO personnel_actions ({ACTION_COLS}) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"
    )))
    .bind(a.id)
    .bind(a.organization_id)
    .bind(a.worker_id)
    .bind(a.action_type.as_str())
    .bind(a.effective_date)
    .bind(&a.reason_code)
    .bind(&a.notes)
    .bind(change)
    .bind(a.status.as_str())
    .bind(a.requested_by)
    .bind(a.approved_by)
    .bind(a.decided_at)
    .bind(a.applied_at)
    .bind(&a.decision_note)
    .bind(a.created_at)
    .bind(a.updated_at)
    .execute(&mut **tx)
    .await
    .map_err(db_err)?;
    Ok(())
}

/// Writes the mutable fields. The change, the worker and the dates of the request never change.
async fn update_action(tx: &mut Tx, a: &PersonnelAction) -> Result<()> {
    sqlx::query(
        "UPDATE personnel_actions SET status = ?, approved_by = ?, decided_at = ?, applied_at = ?,
         decision_note = ?, updated_at = ? WHERE organization_id = ? AND id = ?",
    )
    .bind(a.status.as_str())
    .bind(a.approved_by)
    .bind(a.decided_at)
    .bind(a.applied_at)
    .bind(&a.decision_note)
    .bind(a.updated_at)
    .bind(a.organization_id)
    .bind(a.id)
    .execute(&mut **tx)
    .await
    .map_err(db_err)?;
    Ok(())
}

/// Whether a row with this id exists in the organization. The SQL is always a constant.
async fn exists(tx: &mut Tx, sql: &'static str, org: Uuid, id: Uuid) -> Result<bool> {
    let found: Option<i64> = sqlx::query_scalar(sql)
        .bind(org)
        .bind(id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(db_err)?;
    Ok(found.is_some())
}

/// Checks the references in a requested change exist (early feedback; approval re-checks them).
/// `department_id` is not checked, matching the workers rules.
async fn check_change_refs(
    tx: &mut Tx,
    org: Uuid,
    worker_id: Uuid,
    change: &EmploymentChange,
) -> Result<()> {
    let mut errs = Vec::new();
    if let Some(id) = change.legal_employer_id
        && !exists(
            tx,
            "SELECT 1 FROM legal_employers WHERE organization_id = ? AND id = ?",
            org,
            id,
        )
        .await?
    {
        errs.push(FieldError::new(
            "change.legal_employer_id",
            "refers to a record that does not exist",
        ));
    }
    if let Some(Some(id)) = change.home_location_id
        && !exists(
            tx,
            "SELECT 1 FROM work_locations WHERE organization_id = ? AND id = ?",
            org,
            id,
        )
        .await?
    {
        errs.push(FieldError::new(
            "change.home_location_id",
            "refers to a record that does not exist",
        ));
    }
    if let Some(Some(id)) = change.manager_id {
        if id == worker_id {
            errs.push(FieldError::new(
                "change.manager_id",
                "cannot be the worker themself",
            ));
        } else if !exists(
            tx,
            "SELECT 1 FROM workers WHERE organization_id = ? AND id = ?",
            org,
            id,
        )
        .await?
        {
            errs.push(FieldError::new(
                "change.manager_id",
                "refers to a record that does not exist",
            ));
        }
    }
    if errs.is_empty() {
        Ok(())
    } else {
        Err(Error::Validation(errs))
    }
}

/// Applies an action's change to its worker and marks it `Applied`. The caller audits and commits.
async fn apply_in_tx(
    tx: &mut Tx,
    actor: &Actor,
    mut a: PersonnelAction,
    at: DateTime<Utc>,
) -> Result<PersonnelAction> {
    apply_employment_change(tx, actor, a.worker_id, a.change.clone()).await?;
    a.status = ActionStatus::Applied;
    a.applied_at = Some(at);
    a.updated_at = at;
    update_action(tx, &a).await?;
    Ok(a)
}

/// Requests an action. It starts `Pending`. Needs `PersonnelActionsWrite`.
pub async fn request_action(
    store: &Store,
    actor: &Actor,
    input: NewPersonnelAction,
) -> Result<PersonnelAction> {
    actor.require(Permission::PersonnelActionsWrite)?;
    validate_new_action(&input)?;
    let t = now();
    let action = PersonnelAction {
        id: new_id(),
        organization_id: actor.organization_id,
        worker_id: input.worker_id,
        action_type: input.action_type,
        effective_date: input.effective_date,
        reason_code: input.reason_code.trim().to_string(),
        notes: input.notes.map(|n| n.trim().to_string()),
        change: normalize_change(input.action_type, input.change),
        status: ActionStatus::Pending,
        requested_by: actor.user_id,
        approved_by: None,
        decided_at: None,
        applied_at: None,
        decision_note: None,
        created_at: t,
        updated_at: t,
    };
    let mut tx = store.begin().await?;
    scopes::require_in_scope(&mut tx, actor, action.worker_id).await?;
    let current = worker_status(&mut tx, actor.organization_id, action.worker_id).await?;
    check_precondition(action.action_type, current)?;
    check_change_refs(
        &mut tx,
        actor.organization_id,
        action.worker_id,
        &action.change,
    )
    .await?;
    insert_action(&mut tx, &action).await?;
    audit::record(
        &mut tx,
        actor,
        "request",
        ACTION,
        action.id,
        None::<&()>,
        Some(&action),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(action)
}

/// Approves a pending action. If it is due (`effective_date <= today`) it is applied in the same
/// transaction. Otherwise it stays `Approved` until `apply_due_actions`.
///
/// Needs `PersonnelActionsApprove`. The requester may not approve their own action unless they are Owner.
pub async fn approve_action(
    store: &Store,
    actor: &Actor,
    id: Uuid,
    input: DecisionInput,
    today: NaiveDate,
) -> Result<PersonnelAction> {
    actor.require(Permission::PersonnelActionsApprove)?;
    validate_decision(&input, false)?;
    let mut tx = store.begin().await?;
    let before = load_action(&mut tx, actor.organization_id, id).await?;
    scopes::require_in_scope(&mut tx, actor, before.worker_id).await?;
    if before.status != ActionStatus::Pending {
        return Err(Error::Conflict(format!(
            "action is {}, not pending",
            before.status.as_str()
        )));
    }
    if before.requested_by == actor.user_id && !actor.roles.contains(&AccessRole::Owner) {
        return Err(Error::Forbidden("approve own personnel action".into()));
    }
    // The rules that apply on the effective date are checked now too (WP-112), so an action that
    // would fail later is refused here instead of going stale.
    let current = worker_status(&mut tx, actor.organization_id, before.worker_id).await?;
    check_precondition(before.action_type, current)?;
    preview_employment_change(&mut tx, actor, before.worker_id, &before.change).await?;
    let t = now();
    let mut after = before.clone();
    after.status = ActionStatus::Approved;
    after.approved_by = Some(actor.user_id);
    after.decided_at = Some(t);
    after.decision_note = input.decision_note.map(|n| n.trim().to_string());
    after.updated_at = t;
    update_action(&mut tx, &after).await?;
    if is_due(before.effective_date, today) {
        after = apply_in_tx(&mut tx, actor, after, t).await?;
    }
    audit::record(
        &mut tx,
        actor,
        "approve",
        ACTION,
        id,
        Some(&before),
        Some(&after),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(after)
}

/// Rejects a pending action. A decision note is required. Needs `PersonnelActionsApprove`.
pub async fn reject_action(
    store: &Store,
    actor: &Actor,
    id: Uuid,
    input: DecisionInput,
) -> Result<PersonnelAction> {
    actor.require(Permission::PersonnelActionsApprove)?;
    validate_decision(&input, true)?;
    let mut tx = store.begin().await?;
    let before = load_action(&mut tx, actor.organization_id, id).await?;
    scopes::require_in_scope(&mut tx, actor, before.worker_id).await?;
    if before.status != ActionStatus::Pending {
        return Err(Error::Conflict(format!(
            "action is {}, not pending",
            before.status.as_str()
        )));
    }
    let t = now();
    let mut after = before.clone();
    after.status = ActionStatus::Rejected;
    after.approved_by = Some(actor.user_id);
    after.decided_at = Some(t);
    after.decision_note = input.decision_note.map(|n| n.trim().to_string());
    after.updated_at = t;
    update_action(&mut tx, &after).await?;
    audit::record(
        &mut tx,
        actor,
        "reject",
        ACTION,
        id,
        Some(&before),
        Some(&after),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(after)
}

/// Cancels an action that is not decided yet, or approved but not yet due (WP-112).
/// A pending action may be cancelled by its requester or by someone with `PersonnelActionsApprove`.
/// An approved action needs `PersonnelActionsApprove`, because the requester alone cannot undo a decision.
pub async fn cancel_action(store: &Store, actor: &Actor, id: Uuid) -> Result<PersonnelAction> {
    let mut tx = store.begin().await?;
    let before = load_action(&mut tx, actor.organization_id, id).await?;
    scopes::require_in_scope(&mut tx, actor, before.worker_id).await?;
    match before.status {
        ActionStatus::Pending => {
            if before.requested_by != actor.user_id
                && !actor.has(Permission::PersonnelActionsApprove)
            {
                return Err(Error::Forbidden(
                    "cancel another user's personnel action".into(),
                ));
            }
        }
        ActionStatus::Approved => actor.require(Permission::PersonnelActionsApprove)?,
        other => {
            return Err(Error::Conflict(format!(
                "action is {}, cannot be cancelled",
                other.as_str()
            )));
        }
    }
    let mut after = before.clone();
    after.status = ActionStatus::Cancelled;
    after.updated_at = now();
    update_action(&mut tx, &after).await?;
    audit::record(
        &mut tx,
        actor,
        "cancel",
        ACTION,
        id,
        Some(&before),
        Some(&after),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(after)
}

/// Cancels a personnel action that has not taken effect yet (pending or approved), inside the
/// caller's transaction, for a workflow that is being called off (e.g. a cancelled offboarding).
/// The caller has already checked its own permission. Returns whether the action was cancelled; an
/// applied, rejected, failed or already cancelled action is left as it is.
pub async fn cancel_unapplied_in_tx(tx: &mut Tx, actor: &Actor, id: Uuid) -> Result<bool> {
    let before = load_action(tx, actor.organization_id, id).await?;
    if !matches!(
        before.status,
        ActionStatus::Pending | ActionStatus::Approved
    ) {
        return Ok(false);
    }
    let mut after = before.clone();
    after.status = ActionStatus::Cancelled;
    after.updated_at = now();
    update_action(tx, &after).await?;
    audit::record(tx, actor, "cancel", ACTION, id, Some(&before), Some(&after)).await?;
    Ok(true)
}

/// Applies every approved action whose effective date is on or before `today`, as the system actor.
/// Each action runs in its own transaction, so one failure does not block the others.
///
/// An action that cannot be applied because the rules no longer hold (`Validation` or `Conflict`, for
/// example the worker was terminated by another action) is marked `Failed` with the reason in
/// `decision_note`, and is never retried. Other errors leave it `Approved` for a later run (WP-112).
pub async fn apply_due_actions(
    store: &Store,
    organization_id: Uuid,
    today: NaiveDate,
) -> Result<ApplyReport> {
    let ids: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM personnel_actions WHERE organization_id = ? AND status = 'approved'
         AND effective_date <= ? ORDER BY effective_date, created_at",
    )
    .bind(organization_id)
    .bind(today)
    .fetch_all(&store.pool)
    .await
    .map_err(db_err)?;
    let system = Actor::system(organization_id);
    let mut report = ApplyReport::default();
    for id in ids {
        match apply_one(store, &system, id, today).await {
            Ok(()) => report.applied.push(id),
            Err(e @ (Error::Validation(_) | Error::Conflict(_))) => {
                let reason = failure_reason(&e);
                match mark_failed(store, &system, id, &reason).await {
                    Ok(true) => report.failed.push((id, reason)),
                    // Decided in the meantime (for example cancelled): nothing to mark.
                    Ok(false) => {}
                    Err(me) => report.failed.push((id, format!("{me:?}"))),
                }
            }
            Err(e) => report.failed.push((id, format!("{e:?}"))),
        }
    }
    Ok(report)
}

/// A readable reason for a failed action, from the error that stopped it.
fn failure_reason(e: &Error) -> String {
    match e {
        Error::Validation(errs) => errs
            .iter()
            .map(|f| format!("{}: {}", f.field, f.message))
            .collect::<Vec<_>>()
            .join("; "),
        other => other.to_string(),
    }
}

/// Marks an approved action `Failed`, with `reason` in `decision_note`. Audited as the system.
/// Returns `false` (and writes nothing) when the action is no longer approved.
async fn mark_failed(store: &Store, system: &Actor, id: Uuid, reason: &str) -> Result<bool> {
    let mut tx = store.begin().await?;
    let before = load_action(&mut tx, system.organization_id, id).await?;
    if before.status != ActionStatus::Approved {
        return Ok(false);
    }
    let mut after = before.clone();
    after.status = ActionStatus::Failed;
    after.decision_note = Some(reason.to_string());
    after.updated_at = now();
    update_action(&mut tx, &after).await?;
    audit::record(
        &mut tx,
        system,
        "fail",
        ACTION,
        id,
        Some(&before),
        Some(&after),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(true)
}

async fn apply_one(store: &Store, system: &Actor, id: Uuid, today: NaiveDate) -> Result<()> {
    let mut tx = store.begin().await?;
    let before = load_action(&mut tx, system.organization_id, id).await?;
    if before.status != ActionStatus::Approved || !is_due(before.effective_date, today) {
        return Err(Error::Conflict("action is no longer due".into()));
    }
    let current = worker_status(&mut tx, system.organization_id, before.worker_id).await?;
    check_precondition(before.action_type, current)?;
    let t = now();
    let after = apply_in_tx(&mut tx, system, before.clone(), t).await?;
    audit::record(
        &mut tx,
        system,
        "apply",
        ACTION,
        id,
        Some(&before),
        Some(&after),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(())
}

/// Lists actions, newest effective date first. Needs `PersonnelActionsRead`. Returns one page and
/// the total number of matching actions (before paging).
pub async fn list_actions(
    store: &Store,
    actor: &Actor,
    worker_id: Option<Uuid>,
    status: Option<ActionStatus>,
    page: Page,
) -> Result<(Vec<PersonnelAction>, i64)> {
    actor.require(Permission::PersonnelActionsRead)?;
    let scope = {
        let mut conn = store.pool.acquire().await.map_err(db_err)?;
        if let Some(w) = worker_id {
            scopes::require_in_scope(&mut conn, actor, w).await?;
        }
        scopes::with_self(scopes::worker_scope(&mut conn, actor).await?, actor)
    };
    let (scope_sql, scope_ids) = scopes::scope_clause("worker_id", &scope);
    let status = status.map(|s| s.as_str());
    let mut count_q = sqlx::query_scalar::<_, i64>(sqlx::AssertSqlSafe(format!(
        "SELECT COUNT(*) FROM personnel_actions WHERE organization_id = ?
         AND (? IS NULL OR worker_id = ?) AND (? IS NULL OR status = ?){scope_sql}"
    )))
    .bind(actor.organization_id)
    .bind(worker_id)
    .bind(worker_id)
    .bind(status)
    .bind(status);
    for id in &scope_ids {
        count_q = count_q.bind(*id);
    }
    let total: i64 = count_q.fetch_one(&store.pool).await.map_err(db_err)?;
    let mut rows_q = sqlx::query_as::<_, ActionRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {ACTION_COLS} FROM personnel_actions WHERE organization_id = ?
         AND (? IS NULL OR worker_id = ?) AND (? IS NULL OR status = ?){scope_sql}
         ORDER BY effective_date DESC, created_at DESC
         LIMIT ? OFFSET ?"
    )))
    .bind(actor.organization_id)
    .bind(worker_id)
    .bind(worker_id)
    .bind(status)
    .bind(status);
    for id in &scope_ids {
        rows_q = rows_q.bind(*id);
    }
    let rows = rows_q
        .bind(page.limit)
        .bind(page.offset)
        .fetch_all(&store.pool)
        .await
        .map_err(db_err)?;
    let actions = rows
        .into_iter()
        .map(PersonnelAction::try_from)
        .collect::<Result<Vec<_>>>()?;
    Ok((actions, total))
}

/// One worker's actions, newest effective date first. Allowed for the worker themself (WP-112), or with
/// `PersonnelActionsRead`.
pub async fn worker_history(
    store: &Store,
    actor: &Actor,
    worker_id: Uuid,
) -> Result<Vec<PersonnelAction>> {
    if !actor.is_self(worker_id) {
        actor.require(Permission::PersonnelActionsRead)?;
        let mut conn = store.pool.acquire().await.map_err(db_err)?;
        scopes::require_in_scope(&mut conn, actor, worker_id).await?;
    }
    fetch_actions(store, actor.organization_id, Some(worker_id), None).await
}

/// The query behind the list and history reads. The caller checks permissions.
async fn fetch_actions(
    store: &Store,
    org: Uuid,
    worker_id: Option<Uuid>,
    status: Option<ActionStatus>,
) -> Result<Vec<PersonnelAction>> {
    let status = status.map(|s| s.as_str());
    let rows = sqlx::query_as::<_, ActionRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {ACTION_COLS} FROM personnel_actions WHERE organization_id = ?
         AND (? IS NULL OR worker_id = ?) AND (? IS NULL OR status = ?)
         ORDER BY effective_date DESC, created_at DESC"
    )))
    .bind(org)
    .bind(worker_id)
    .bind(worker_id)
    .bind(status)
    .bind(status)
    .fetch_all(&store.pool)
    .await
    .map_err(db_err)?;
    rows.into_iter().map(PersonnelAction::try_from).collect()
}

/// One action. Needs `PersonnelActionsRead`.
pub async fn get_action(store: &Store, actor: &Actor, id: Uuid) -> Result<PersonnelAction> {
    actor.require(Permission::PersonnelActionsRead)?;
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    let action = load_action(&mut conn, actor.organization_id, id).await?;
    scopes::require_in_scope(&mut conn, actor, action.worker_id).await?;
    Ok(action)
}

/// For other modules (offers, imports): records an action with the given status inside the caller's
/// transaction, after the same validation and precondition checks as `request_action`. No permission
/// check: the caller decides. `Approved` sets `approved_by`/`decided_at` to the actor; `Applied` also sets
/// `applied_at` but does **not** change the worker (the caller applies the change itself).
pub async fn insert_action_in_tx(
    tx: &mut Tx,
    actor: &Actor,
    input: NewPersonnelAction,
    status: ActionStatus,
) -> Result<PersonnelAction> {
    validate_new_action(&input)?;
    let t = now();
    let decided = matches!(status, ActionStatus::Approved | ActionStatus::Applied);
    let action = PersonnelAction {
        id: new_id(),
        organization_id: actor.organization_id,
        worker_id: input.worker_id,
        action_type: input.action_type,
        effective_date: input.effective_date,
        reason_code: input.reason_code.trim().to_string(),
        notes: input.notes.map(|n| n.trim().to_string()),
        change: normalize_change(input.action_type, input.change),
        status,
        requested_by: actor.user_id,
        approved_by: decided.then_some(actor.user_id),
        decided_at: decided.then_some(t),
        applied_at: (status == ActionStatus::Applied).then_some(t),
        decision_note: None,
        created_at: t,
        updated_at: t,
    };
    let current = worker_status(tx, actor.organization_id, action.worker_id).await?;
    check_precondition(action.action_type, current)?;
    check_change_refs(tx, actor.organization_id, action.worker_id, &action.change).await?;
    insert_action(tx, &action).await?;
    audit::record(
        tx,
        actor,
        "record",
        ACTION,
        action.id,
        None::<&()>,
        Some(&action),
    )
    .await?;
    Ok(action)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audit::{AuditQuery, list_page as audit_list};
    use crate::db::Page;
    use crate::organization::create_legal_employer;
    use crate::testing::{actor_with, setup};
    use crate::workers::{create_worker, get_worker};
    use hrms_core::organization::{Address, NewLegalEmployer};
    use hrms_core::scopes::{NewUserScope, ScopeKind};
    use hrms_core::workers::{ContractorEntity, FlsaStatus, NewWorker, WorkerStatus, WorkerType};

    /// A manager with no linked worker, whose scope covers the legal employer of `w`.
    async fn scoped_manager(store: &Store, owner: &Actor, w: Uuid) -> Actor {
        let employer = get_worker(store, owner, w).await.unwrap().legal_employer_id;
        let mgr = actor_with(store, owner, &[AccessRole::Manager]).await;
        crate::scopes::add_user_scope(
            store,
            owner,
            mgr.user_id,
            NewUserScope {
                kind: ScopeKind::LegalEmployer,
                ref_id: employer,
            },
        )
        .await
        .unwrap();
        mgr
    }

    fn day(s: &str) -> NaiveDate {
        s.parse().unwrap()
    }

    const PAST: &str = "2026-01-05";
    const TODAY: &str = "2026-06-01";

    async fn worker(store: &Store, owner: &Actor) -> Uuid {
        let e = create_legal_employer(
            store,
            owner,
            NewLegalEmployer {
                // Employer names are unique per organization, so each fixture gets its own.
                name: format!("Studio {}", hrms_core::ids::new_id()),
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
        .unwrap();
        create_worker(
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
                worker_type: WorkerType::Employee,
                status: WorkerStatus::Candidate,
                legal_employer_id: e.id,
                home_location_id: None,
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

    fn hire(worker_id: Uuid, effective: &str) -> NewPersonnelAction {
        NewPersonnelAction {
            worker_id,
            action_type: ActionType::Hire,
            effective_date: day(effective),
            reason_code: "new_hire".into(),
            notes: None,
            change: EmploymentChange {
                status: Some(WorkerStatus::Active),
                start_date: Some(Some(day(effective))),
                ..Default::default()
            },
        }
    }

    fn termination(worker_id: Uuid, effective: &str) -> NewPersonnelAction {
        NewPersonnelAction {
            worker_id,
            action_type: ActionType::Termination,
            effective_date: day(effective),
            reason_code: "voluntary_resignation".into(),
            notes: None,
            change: EmploymentChange {
                status: Some(WorkerStatus::Terminated),
                end_date: Some(Some(day(effective))),
                ..Default::default()
            },
        }
    }

    fn no_note() -> DecisionInput {
        DecisionInput::default()
    }

    fn fields(r: Result<impl std::fmt::Debug>) -> Vec<String> {
        let Err(Error::Validation(errs)) = r else {
            panic!("expected validation error, got {r:?}")
        };
        errs.into_iter().map(|e| e.field).collect()
    }

    #[tokio::test]
    async fn request_starts_pending_and_is_audited() {
        let (store, owner) = setup().await;
        let w = worker(&store, &owner).await;
        let a = request_action(&store, &owner, hire(w, PAST)).await.unwrap();
        assert_eq!(a.status, ActionStatus::Pending);
        assert_eq!(a.requested_by, owner.user_id);
        let log = audit_list(
            &store,
            &owner,
            &AuditQuery {
                entity_id: Some(a.id),
                ..Default::default()
            },
            Page {
                limit: 1000,
                offset: 0,
            },
        )
        .await
        .unwrap()
        .0;
        assert!(log.iter().any(|l| l.action == "request"));
    }

    #[tokio::test]
    async fn request_checks_worker_and_references() {
        let (store, owner) = setup().await;
        let w = worker(&store, &owner).await;
        assert!(matches!(
            request_action(&store, &owner, hire(Uuid::now_v7(), PAST)).await,
            Err(Error::NotFound(WORKER))
        ));
        let bad_manager = NewPersonnelAction {
            action_type: ActionType::ManagerChange,
            change: EmploymentChange {
                manager_id: Some(Some(w)),
                ..Default::default()
            },
            ..hire(w, PAST)
        };
        assert_eq!(
            fields(request_action(&store, &owner, bad_manager).await),
            ["change.manager_id"]
        );
        let bad_location = NewPersonnelAction {
            action_type: ActionType::Transfer,
            change: EmploymentChange {
                home_location_id: Some(Some(Uuid::now_v7())),
                ..Default::default()
            },
            ..hire(w, PAST)
        };
        assert_eq!(
            fields(request_action(&store, &owner, bad_location).await),
            ["change.home_location_id"]
        );
    }

    #[tokio::test]
    async fn approve_past_date_applies_change_to_worker() {
        let (store, owner) = setup().await;
        let w = worker(&store, &owner).await;
        let a = request_action(&store, &owner, hire(w, PAST)).await.unwrap();
        let done = approve_action(&store, &owner, a.id, no_note(), day(TODAY))
            .await
            .unwrap();
        assert_eq!(done.status, ActionStatus::Applied);
        assert!(done.applied_at.is_some());
        assert_eq!(done.approved_by, Some(owner.user_id));
        let stored = get_worker(&store, &owner, w).await.unwrap();
        assert_eq!(stored.status, WorkerStatus::Active);
        assert_eq!(stored.start_date, Some(day(PAST)));
    }

    #[tokio::test]
    async fn future_date_stays_approved_until_apply_due() {
        let (store, owner) = setup().await;
        let w = worker(&store, &owner).await;
        let a = request_action(&store, &owner, hire(w, "2026-07-01"))
            .await
            .unwrap();
        let approved = approve_action(&store, &owner, a.id, no_note(), day(TODAY))
            .await
            .unwrap();
        assert_eq!(approved.status, ActionStatus::Approved);
        assert_eq!(
            get_worker(&store, &owner, w).await.unwrap().status,
            WorkerStatus::Candidate
        );

        let early = apply_due_actions(&store, owner.organization_id, day(TODAY))
            .await
            .unwrap();
        assert_eq!(early, ApplyReport::default());

        let later = apply_due_actions(&store, owner.organization_id, day("2026-07-01"))
            .await
            .unwrap();
        assert_eq!(later.applied, vec![a.id]);
        assert!(later.failed.is_empty());
        let after = get_action(&store, &owner, a.id).await.unwrap();
        assert_eq!(after.status, ActionStatus::Applied);
        assert_eq!(
            get_worker(&store, &owner, w).await.unwrap().status,
            WorkerStatus::Active
        );
    }

    #[tokio::test]
    async fn termination_applies_status_and_end_date() {
        let (store, owner) = setup().await;
        let w = worker(&store, &owner).await;
        let hired = request_action(&store, &owner, hire(w, PAST)).await.unwrap();
        approve_action(&store, &owner, hired.id, no_note(), day(TODAY))
            .await
            .unwrap();
        let t = request_action(&store, &owner, termination(w, "2026-03-31"))
            .await
            .unwrap();
        approve_action(&store, &owner, t.id, no_note(), day(TODAY))
            .await
            .unwrap();
        let stored = get_worker(&store, &owner, w).await.unwrap();
        assert_eq!(stored.status, WorkerStatus::Terminated);
        assert_eq!(stored.end_date, Some(day("2026-03-31")));
    }

    #[tokio::test]
    async fn self_approval_blocked_for_hr_admin_allowed_for_owner() {
        let (store, owner) = setup().await;
        let w = worker(&store, &owner).await;
        let hr = actor_with(&store, &owner, &[AccessRole::HrAdmin]).await;
        let mine = request_action(&store, &hr, hire(w, PAST)).await.unwrap();
        assert!(matches!(
            approve_action(&store, &hr, mine.id, no_note(), day(TODAY)).await,
            Err(Error::Forbidden(_))
        ));
        let by_owner = request_action(&store, &owner, hire(w, PAST)).await.unwrap();
        let done = approve_action(&store, &owner, by_owner.id, no_note(), day(TODAY))
            .await
            .unwrap();
        assert_eq!(done.status, ActionStatus::Applied);
    }

    #[tokio::test]
    async fn hr_admin_can_approve_another_users_request() {
        let (store, owner) = setup().await;
        let w = worker(&store, &owner).await;
        let mgr = scoped_manager(&store, &owner, w).await;
        let hr = actor_with(&store, &owner, &[AccessRole::HrAdmin]).await;
        let a = request_action(&store, &mgr, hire(w, PAST)).await.unwrap();
        let done = approve_action(&store, &hr, a.id, no_note(), day(TODAY))
            .await
            .unwrap();
        assert_eq!(done.status, ActionStatus::Applied);
    }

    #[tokio::test]
    async fn manager_can_request_but_not_approve() {
        let (store, owner) = setup().await;
        let w = worker(&store, &owner).await;
        let mgr = scoped_manager(&store, &owner, w).await;
        let a = request_action(&store, &mgr, hire(w, PAST)).await.unwrap();
        assert!(matches!(
            approve_action(&store, &mgr, a.id, no_note(), day(TODAY)).await,
            Err(Error::Forbidden(_))
        ));
        assert!(matches!(
            reject_action(
                &store,
                &mgr,
                a.id,
                DecisionInput {
                    decision_note: Some("no".into())
                }
            )
            .await,
            Err(Error::Forbidden(_))
        ));
    }

    #[tokio::test]
    async fn reject_requires_note() {
        let (store, owner) = setup().await;
        let w = worker(&store, &owner).await;
        let a = request_action(&store, &owner, hire(w, PAST)).await.unwrap();
        assert_eq!(
            fields(reject_action(&store, &owner, a.id, no_note()).await),
            ["decision_note"]
        );
        let r = reject_action(
            &store,
            &owner,
            a.id,
            DecisionInput {
                decision_note: Some("budget".into()),
            },
        )
        .await
        .unwrap();
        assert_eq!(r.status, ActionStatus::Rejected);
        assert_eq!(r.decision_note.as_deref(), Some("budget"));
        assert_eq!(
            get_worker(&store, &owner, w).await.unwrap().status,
            WorkerStatus::Candidate
        );
    }

    #[tokio::test]
    async fn cancel_only_while_pending_and_by_requester_or_approver() {
        let (store, owner) = setup().await;
        let w = worker(&store, &owner).await;
        let mgr = scoped_manager(&store, &owner, w).await;
        let other = scoped_manager(&store, &owner, w).await;
        let a = request_action(&store, &mgr, hire(w, PAST)).await.unwrap();
        assert!(matches!(
            cancel_action(&store, &other, a.id).await,
            Err(Error::Forbidden(_))
        ));
        let c = cancel_action(&store, &mgr, a.id).await.unwrap();
        assert_eq!(c.status, ActionStatus::Cancelled);
        assert!(matches!(
            cancel_action(&store, &mgr, a.id).await,
            Err(Error::Conflict(_))
        ));

        let b = request_action(&store, &mgr, hire(w, PAST)).await.unwrap();
        approve_action(&store, &owner, b.id, no_note(), day(TODAY))
            .await
            .unwrap();
        assert!(matches!(
            cancel_action(&store, &mgr, b.id).await,
            Err(Error::Conflict(_))
        ));
    }

    #[tokio::test]
    async fn list_filters_by_worker_and_status() {
        let (store, owner) = setup().await;
        let w1 = worker(&store, &owner).await;
        let w2 = worker(&store, &owner).await;
        let a = request_action(&store, &owner, hire(w1, PAST))
            .await
            .unwrap();
        request_action(&store, &owner, hire(w2, PAST))
            .await
            .unwrap();
        approve_action(&store, &owner, a.id, no_note(), day(TODAY))
            .await
            .unwrap();
        assert_eq!(
            list_actions(
                &store,
                &owner,
                None,
                None,
                Page {
                    limit: 1000,
                    offset: 0
                }
            )
            .await
            .unwrap()
            .0
            .len(),
            2
        );
        let mine = list_actions(
            &store,
            &owner,
            Some(w1),
            None,
            Page {
                limit: 1000,
                offset: 0,
            },
        )
        .await
        .unwrap()
        .0;
        assert_eq!(mine.len(), 1);
        assert_eq!(mine[0].id, a.id);
        let pending = list_actions(
            &store,
            &owner,
            None,
            Some(ActionStatus::Pending),
            Page {
                limit: 1000,
                offset: 0,
            },
        )
        .await
        .unwrap()
        .0;
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].worker_id, w2);
    }

    /// A request with the given type, effective date and change, for the worker.
    fn act(
        worker_id: Uuid,
        action_type: ActionType,
        effective: &str,
        change: EmploymentChange,
    ) -> NewPersonnelAction {
        NewPersonnelAction {
            worker_id,
            action_type,
            effective_date: day(effective),
            reason_code: "test".into(),
            notes: None,
            change,
        }
    }

    fn status_change(status: WorkerStatus) -> EmploymentChange {
        EmploymentChange {
            status: Some(status),
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn requests_respect_the_worker_state() {
        let (store, owner) = setup().await;
        let w = worker(&store, &owner).await;
        let term = || termination(w, "2026-03-31");
        // A candidate cannot be terminated or put on leave.
        assert!(matches!(
            request_action(&store, &owner, term()).await,
            Err(Error::Conflict(_))
        ));
        assert!(matches!(
            request_action(
                &store,
                &owner,
                act(
                    w,
                    ActionType::LeaveStart,
                    "2026-03-31",
                    status_change(WorkerStatus::Inactive)
                )
            )
            .await,
            Err(Error::Conflict(_))
        ));
        // A candidate cannot be rehired.
        assert!(matches!(
            request_action(
                &store,
                &owner,
                act(
                    w,
                    ActionType::Rehire,
                    "2026-03-31",
                    EmploymentChange {
                        status: Some(WorkerStatus::Active),
                        start_date: Some(Some(day("2026-03-31"))),
                        ..Default::default()
                    }
                )
            )
            .await,
            Err(Error::Conflict(_))
        ));

        let h = request_action(&store, &owner, hire(w, PAST)).await.unwrap();
        approve_action(&store, &owner, h.id, no_note(), day(TODAY))
            .await
            .unwrap();
        // An active worker cannot be hired again, nor rehired.
        assert!(matches!(
            request_action(&store, &owner, hire(w, "2026-07-01")).await,
            Err(Error::Conflict(_))
        ));
        assert!(matches!(
            request_action(
                &store,
                &owner,
                act(
                    w,
                    ActionType::Rehire,
                    "2026-07-01",
                    EmploymentChange {
                        status: Some(WorkerStatus::Active),
                        start_date: Some(Some(day("2026-07-01"))),
                        ..Default::default()
                    }
                )
            )
            .await,
            Err(Error::Conflict(_))
        ));

        // Terminate, then a rehire clears the end date and reactivates the worker.
        let t = request_action(&store, &owner, termination(w, PAST))
            .await
            .unwrap();
        approve_action(&store, &owner, t.id, no_note(), day(TODAY))
            .await
            .unwrap();
        assert_eq!(
            get_worker(&store, &owner, w).await.unwrap().status,
            WorkerStatus::Terminated
        );
        let back = request_action(
            &store,
            &owner,
            act(
                w,
                ActionType::Rehire,
                "2026-02-01",
                EmploymentChange {
                    status: Some(WorkerStatus::Active),
                    start_date: Some(Some(day("2026-02-01"))),
                    ..Default::default()
                },
            ),
        )
        .await
        .unwrap();
        assert_eq!(back.change.end_date, Some(None));
        approve_action(&store, &owner, back.id, no_note(), day(TODAY))
            .await
            .unwrap();
        let stored = get_worker(&store, &owner, w).await.unwrap();
        assert_eq!(stored.status, WorkerStatus::Active);
        assert_eq!(stored.end_date, None);
    }

    #[tokio::test]
    async fn approval_refuses_a_change_that_would_fail_on_its_date() {
        let (store, owner) = setup().await;
        let w = worker(&store, &owner).await;
        // An employee with an FLSA status cannot become a contractor without clearing it.
        let to_contractor = act(
            w,
            ActionType::TypeChange,
            "2026-07-01",
            EmploymentChange {
                worker_type: Some(WorkerType::Contractor),
                contractor_entity: Some(Some(ContractorEntity::Individual)),
                ..Default::default()
            },
        );
        let a = request_action(&store, &owner, to_contractor).await.unwrap();
        assert_eq!(
            fields(approve_action(&store, &owner, a.id, no_note(), day(TODAY)).await),
            ["flsa_status"]
        );
        // Nothing was written: the action is still pending and the worker unchanged.
        assert_eq!(
            get_action(&store, &owner, a.id).await.unwrap().status,
            ActionStatus::Pending
        );
        assert_eq!(
            get_worker(&store, &owner, w).await.unwrap().worker_type,
            WorkerType::Employee
        );
    }

    #[tokio::test]
    async fn stale_future_action_fails_once_and_is_not_retried() {
        let (store, owner) = setup().await;
        let w = worker(&store, &owner).await;
        let hired = request_action(&store, &owner, hire(w, PAST)).await.unwrap();
        approve_action(&store, &owner, hired.id, no_note(), day("2026-01-10"))
            .await
            .unwrap();

        // Two future terminations, both approved while the worker is active.
        let early = request_action(&store, &owner, termination(w, "2026-02-15"))
            .await
            .unwrap();
        approve_action(&store, &owner, early.id, no_note(), day("2026-01-10"))
            .await
            .unwrap();
        let late = request_action(&store, &owner, termination(w, "2026-03-31"))
            .await
            .unwrap();
        approve_action(&store, &owner, late.id, no_note(), day("2026-01-10"))
            .await
            .unwrap();
        assert_eq!(
            get_action(&store, &owner, late.id).await.unwrap().status,
            ActionStatus::Approved
        );

        // The early one applies first, so the late one is stale when its date comes.
        let first = apply_due_actions(&store, owner.organization_id, day("2026-02-15"))
            .await
            .unwrap();
        assert_eq!(first.applied, vec![early.id]);

        let report = apply_due_actions(&store, owner.organization_id, day("2026-03-31"))
            .await
            .unwrap();
        assert!(report.applied.is_empty());
        assert_eq!(report.failed.len(), 1);
        assert_eq!(report.failed[0].0, late.id);
        assert!(
            report.failed[0]
                .1
                .contains("cannot termination a worker who is terminated")
        );

        let failed = get_action(&store, &owner, late.id).await.unwrap();
        assert_eq!(failed.status, ActionStatus::Failed);
        assert!(failed.decision_note.unwrap().contains("terminated"));
        let listed = list_actions(
            &store,
            &owner,
            None,
            Some(ActionStatus::Failed),
            Page {
                limit: 1000,
                offset: 0,
            },
        )
        .await
        .unwrap()
        .0;
        assert_eq!(listed.len(), 1);

        // A failed action is never retried.
        let again = apply_due_actions(&store, owner.organization_id, day("2026-03-31"))
            .await
            .unwrap();
        assert_eq!(again, ApplyReport::default());
        assert_eq!(
            get_action(&store, &owner, late.id).await.unwrap().status,
            ActionStatus::Failed
        );
        assert_eq!(
            get_worker(&store, &owner, w).await.unwrap().status,
            WorkerStatus::Terminated
        );
    }

    #[tokio::test]
    async fn approved_action_can_be_cancelled_by_an_approver_only() {
        let (store, owner) = setup().await;
        let w = worker(&store, &owner).await;
        let mgr = scoped_manager(&store, &owner, w).await;
        let a = request_action(&store, &mgr, hire(w, "2026-07-01"))
            .await
            .unwrap();
        let approved = approve_action(&store, &owner, a.id, no_note(), day(TODAY))
            .await
            .unwrap();
        assert_eq!(approved.status, ActionStatus::Approved);

        assert!(matches!(
            cancel_action(&store, &mgr, a.id).await,
            Err(Error::Forbidden(_))
        ));
        assert_eq!(
            get_action(&store, &owner, a.id).await.unwrap().status,
            ActionStatus::Approved
        );

        let c = cancel_action(&store, &owner, a.id).await.unwrap();
        assert_eq!(c.status, ActionStatus::Cancelled);
        // Cancelled is final, and the hire never happens.
        assert!(matches!(
            cancel_action(&store, &owner, a.id).await,
            Err(Error::Conflict(_))
        ));
        let later = apply_due_actions(&store, owner.organization_id, day("2026-07-01"))
            .await
            .unwrap();
        assert_eq!(later, ApplyReport::default());
        assert_eq!(
            get_worker(&store, &owner, w).await.unwrap().status,
            WorkerStatus::Candidate
        );
    }

    #[tokio::test]
    async fn other_organization_cannot_see_or_decide() {
        let (store, owner) = setup().await;
        let w = worker(&store, &owner).await;
        let a = request_action(&store, &owner, hire(w, PAST)).await.unwrap();

        let other_org = crate::users::init_organization(
            &store,
            "Other Org",
            crate::users::NewUser {
                email: format!("{}@other.dev", new_id()),
                display_name: "Other".into(),
                password: None,
                roles: vec![],
                worker_id: None,
            },
        )
        .await
        .unwrap();
        let outsider = crate::users::authenticate(&store, &other_org.token)
            .await
            .unwrap();
        assert!(matches!(
            get_action(&store, &outsider, a.id).await,
            Err(Error::NotFound(_))
        ));
        assert!(
            list_actions(
                &store,
                &outsider,
                None,
                None,
                Page {
                    limit: 1000,
                    offset: 0
                }
            )
            .await
            .unwrap()
            .0
            .is_empty()
        );
        assert!(matches!(
            approve_action(&store, &outsider, a.id, no_note(), day(TODAY)).await,
            Err(Error::NotFound(_))
        ));
    }
}
