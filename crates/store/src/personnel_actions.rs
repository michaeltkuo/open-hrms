//! Personnel actions (WP-104): request → approve/reject/cancel → apply. Follows the shape of `organization.rs`.
//!
//! Applying an action calls `workers::apply_employment_change` in the same transaction as the status
//! update and the audit entry. `today` is a parameter so the due-date rule is testable.
use chrono::{DateTime, NaiveDate, Utc};
use hrms_core::auth::{AccessRole, Actor, Permission};
use hrms_core::ids::new_id;
use hrms_core::personnel_actions::*;
use hrms_core::workers::EmploymentChange;
use hrms_core::{Error, FieldError, Result};
use sqlx::sqlite::SqliteConnection;
use uuid::Uuid;

use crate::Store;
use crate::audit;
use crate::db::{Tx, db_err, now};
use crate::workers::apply_employment_change;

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
    if !exists(
        &mut tx,
        "SELECT 1 FROM workers WHERE organization_id = ? AND id = ?",
        actor.organization_id,
        action.worker_id,
    )
    .await?
    {
        return Err(Error::NotFound(WORKER));
    }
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
    if before.status != ActionStatus::Pending {
        return Err(Error::Conflict(format!(
            "action is {}, not pending",
            before.status.as_str()
        )));
    }
    if before.requested_by == actor.user_id && !actor.roles.contains(&AccessRole::Owner) {
        return Err(Error::Forbidden("approve own personnel action".into()));
    }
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

/// Cancels a pending action. Only the requester or someone with `PersonnelActionsApprove` may cancel.
pub async fn cancel_action(store: &Store, actor: &Actor, id: Uuid) -> Result<PersonnelAction> {
    let mut tx = store.begin().await?;
    let before = load_action(&mut tx, actor.organization_id, id).await?;
    if before.requested_by != actor.user_id && !actor.has(Permission::PersonnelActionsApprove) {
        return Err(Error::Forbidden(
            "cancel another user's personnel action".into(),
        ));
    }
    if before.status != ActionStatus::Pending {
        return Err(Error::Conflict(format!(
            "action is {}, not pending",
            before.status.as_str()
        )));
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

/// Applies every approved action whose effective date is on or before `today`, as the system actor.
/// Each action runs in its own transaction, so one failure does not block the others.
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
            Err(e) => report.failed.push((id, format!("{e:?}"))),
        }
    }
    Ok(report)
}

async fn apply_one(store: &Store, system: &Actor, id: Uuid, today: NaiveDate) -> Result<()> {
    let mut tx = store.begin().await?;
    let before = load_action(&mut tx, system.organization_id, id).await?;
    if before.status != ActionStatus::Approved || !is_due(before.effective_date, today) {
        return Err(Error::Conflict("action is no longer due".into()));
    }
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

/// Lists actions, newest effective date first. Needs `PersonnelActionsRead`.
pub async fn list_actions(
    store: &Store,
    actor: &Actor,
    worker_id: Option<Uuid>,
    status: Option<ActionStatus>,
) -> Result<Vec<PersonnelAction>> {
    actor.require(Permission::PersonnelActionsRead)?;
    let status = status.map(|s| s.as_str());
    let rows = sqlx::query_as::<_, ActionRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {ACTION_COLS} FROM personnel_actions WHERE organization_id = ?
         AND (? IS NULL OR worker_id = ?) AND (? IS NULL OR status = ?)
         ORDER BY effective_date DESC, created_at DESC"
    )))
    .bind(actor.organization_id)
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
    load_action(&mut conn, actor.organization_id, id).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audit::{AuditQuery, list as audit_list};
    use crate::organization::create_legal_employer;
    use crate::testing::{actor_with, setup};
    use crate::workers::{create_worker, get_worker};
    use hrms_core::organization::{Address, NewLegalEmployer};
    use hrms_core::workers::{FlsaStatus, NewWorker, WorkerStatus, WorkerType};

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
                name: "Studio LLC".into(),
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
        )
        .await
        .unwrap();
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
        let mgr = actor_with(&store, &owner, &[AccessRole::Manager]).await;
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
        let mgr = actor_with(&store, &owner, &[AccessRole::Manager]).await;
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
        let mgr = actor_with(&store, &owner, &[AccessRole::Manager]).await;
        let other = actor_with(&store, &owner, &[AccessRole::Manager]).await;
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
            list_actions(&store, &owner, None, None)
                .await
                .unwrap()
                .len(),
            2
        );
        let mine = list_actions(&store, &owner, Some(w1), None).await.unwrap();
        assert_eq!(mine.len(), 1);
        assert_eq!(mine[0].id, a.id);
        let pending = list_actions(&store, &owner, None, Some(ActionStatus::Pending))
            .await
            .unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].worker_id, w2);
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
            list_actions(&store, &outsider, None, None)
                .await
                .unwrap()
                .is_empty()
        );
        assert!(matches!(
            approve_action(&store, &outsider, a.id, no_note(), day(TODAY)).await,
            Err(Error::NotFound(_))
        ));
    }
}
