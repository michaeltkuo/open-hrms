//! Pay inputs (WP-405): persistence and services. Follows the reference slice (`organization.rs`):
//! permission check → validate → read references → transaction → audit → commit.
//!
//! Reads and reference checks run before a transaction is opened, so no service here holds a
//! transaction while it acquires a pool connection (the in-memory test store has only one).
use chrono::{DateTime, NaiveDate, Utc};
use hrms_core::agreements::PayBasis;
use hrms_core::auth::{Actor, Permission};
use hrms_core::ids::new_id;
use hrms_core::money::Cents;
use hrms_core::pay_inputs::*;
use hrms_core::{Error, FieldError, Result};
use uuid::Uuid;

use crate::Store;
use crate::agreements::current_agreement;
use crate::audit;
use crate::db::{Tx, db_err, now};
use crate::webhooks;

const ENTITY: &str = "pay_input";
/// Emitted when an input is approved. Payload: ids and non-sensitive fields only.
pub const EVENT_APPROVED: &str = "pay_input.approved";

#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    organization_id: Uuid,
    worker_id: Uuid,
    date: NaiveDate,
    kind: String,
    amount_cents: Option<i64>,
    note: Option<String>,
    status: String,
    pay_run_id: Option<Uuid>,
    created_by: Uuid,
    decided_by: Option<Uuid>,
    decided_at: Option<DateTime<Utc>>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl Row {
    fn into_input(self) -> Result<PayInput> {
        Ok(PayInput {
            id: self.id,
            organization_id: self.organization_id,
            worker_id: self.worker_id,
            date: self.date,
            kind: serde_json::from_str(&self.kind).map_err(Error::internal)?,
            amount: self.amount_cents.map(Cents),
            note: self.note,
            status: InputStatus::parse(&self.status)
                .ok_or_else(|| Error::internal("unknown pay input status"))?,
            pay_run_id: self.pay_run_id,
            created_by: self.created_by,
            decided_by: self.decided_by,
            decided_at: self.decided_at,
            created_at: self.created_at,
            updated_at: self.updated_at,
        })
    }
}

const COLS: &str = "id, organization_id, worker_id, date, kind, amount_cents, note, status, pay_run_id, created_by, decided_by, decided_at, created_at, updated_at";

fn invalid(field: &str, message: &str) -> Error {
    Error::Validation(vec![FieldError::new(field, message)])
}

/// Who may write an input. The worker may submit their own units and reimbursements (humans only).
/// Everything else, and every change by someone else, needs `PayManage`. Checked against the
/// stored kind and the new kind, so a worker cannot turn a bonus into units.
fn authorize_write(actor: &Actor, worker_id: Uuid, kind: &InputKind) -> Result<()> {
    if actor.is_human() && actor.is_self(worker_id) && kind.is_self_service() {
        return Ok(());
    }
    actor.require(Permission::PayManage)
}

/// Loads one input in the caller's organization. Other organizations' inputs read as not found.
async fn load(store: &Store, actor: &Actor, id: Uuid) -> Result<PayInput> {
    sqlx::query_as::<_, Row>(sqlx::AssertSqlSafe(format!(
        "SELECT {COLS} FROM pay_inputs WHERE organization_id = ? AND id = ?"
    )))
    .bind(actor.organization_id)
    .bind(id)
    .fetch_optional(&store.pool)
    .await
    .map_err(db_err)?
    .ok_or(Error::NotFound(ENTITY))?
    .into_input()
}

/// Checks that the worker exists, that a unit's job role exists, and that a commission sale has a
/// commission line in the worker's agreement on the sale date. Reads only; opens no transaction.
async fn check_references(
    store: &Store,
    actor: &Actor,
    worker_id: Uuid,
    date: NaiveDate,
    kind: &InputKind,
) -> Result<()> {
    let org = actor.organization_id;
    let (workers,): (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM workers WHERE organization_id = ? AND id = ?")
            .bind(org)
            .bind(worker_id)
            .fetch_one(&store.pool)
            .await
            .map_err(db_err)?;
    if workers == 0 {
        return Err(invalid("worker_id", "does not exist"));
    }
    match kind {
        InputKind::Units {
            role_id: Some(role),
            ..
        } => {
            let (roles,): (i64,) = sqlx::query_as(
                "SELECT COUNT(*) FROM job_roles WHERE organization_id = ? AND id = ?",
            )
            .bind(org)
            .bind(role)
            .fetch_one(&store.pool)
            .await
            .map_err(db_err)?;
            if roles == 0 {
                return Err(invalid("role_id", "does not exist"));
            }
        }
        InputKind::CommissionSale { .. } => {
            let agreement = current_agreement(store, actor, worker_id, date).await?;
            let has_line =
                agreement.is_some_and(|a| a.lines.iter().any(|l| l.basis == PayBasis::Commission));
            if !has_line {
                return Err(invalid(
                    "kind",
                    "the worker's agreement on this date has no commission pay line",
                ));
            }
        }
        _ => {}
    }
    Ok(())
}

async fn insert(tx: &mut Tx, p: &PayInput) -> Result<()> {
    let kind = serde_json::to_string(&p.kind).map_err(Error::internal)?;
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "INSERT INTO pay_inputs ({COLS}) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"
    )))
    .bind(p.id)
    .bind(p.organization_id)
    .bind(p.worker_id)
    .bind(p.date)
    .bind(kind)
    .bind(p.amount.map(|c| c.0))
    .bind(&p.note)
    .bind(p.status.as_str())
    .bind(p.pay_run_id)
    .bind(p.created_by)
    .bind(p.decided_by)
    .bind(p.decided_at)
    .bind(p.created_at)
    .bind(p.updated_at)
    .execute(&mut **tx)
    .await
    .map_err(db_err)?;
    Ok(())
}

/// Records a new input in `submitted` status. Needs `PayManage`, or the worker themself for units
/// and reimbursements.
pub async fn create_pay_input(
    store: &Store,
    actor: &Actor,
    input: NewPayInput,
) -> Result<PayInput> {
    authorize_write(actor, input.worker_id, &input.kind)?;
    validate_new_pay_input(&input)?;
    check_references(store, actor, input.worker_id, input.date, &input.kind).await?;
    let t = now();
    let p = PayInput {
        id: new_id(),
        organization_id: actor.organization_id,
        worker_id: input.worker_id,
        date: input.date,
        kind: input.kind,
        amount: input.amount,
        note: input.note,
        status: InputStatus::Submitted,
        pay_run_id: None,
        created_by: actor.user_id,
        decided_by: None,
        decided_at: None,
        created_at: t,
        updated_at: t,
    };
    let mut tx = store.begin().await?;
    insert(&mut tx, &p).await?;
    audit::record(
        &mut tx,
        actor,
        "create",
        ENTITY,
        p.id,
        None::<&()>,
        Some(&p),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(p)
}

/// `POST /me/pay-inputs`: the same as `create_pay_input` for the signed-in account's own worker.
pub async fn create_my_pay_input(
    store: &Store,
    actor: &Actor,
    input: NewMyPayInput,
) -> Result<PayInput> {
    let worker_id = actor
        .worker_id
        .ok_or_else(|| Error::Forbidden("no worker record is linked to this account".into()))?;
    create_pay_input(store, actor, input.for_worker(worker_id)).await
}

/// Edits a submitted input. Once approved, rejected or included it is frozen (409).
pub async fn update_pay_input(
    store: &Store,
    actor: &Actor,
    id: Uuid,
    input: UpdatePayInput,
) -> Result<PayInput> {
    let before = load(store, actor, id).await?;
    authorize_write(actor, before.worker_id, &before.kind)?;
    let mut after = before.clone();
    if let Some(d) = input.date {
        after.date = d;
    }
    if let Some(k) = input.kind {
        after.kind = k;
    }
    if let Some(a) = input.amount {
        after.amount = a;
    }
    if let Some(n) = input.note {
        after.note = n;
    }
    authorize_write(actor, before.worker_id, &after.kind)?;
    if before.status != InputStatus::Submitted {
        return Err(Error::Conflict(format!(
            "pay input is {}; only submitted inputs can be edited",
            before.status.as_str()
        )));
    }
    validate_pay_input(after.date, &after.kind, after.amount, after.note.as_deref())?;
    check_references(store, actor, after.worker_id, after.date, &after.kind).await?;
    after.updated_at = now();
    let kind = serde_json::to_string(&after.kind).map_err(Error::internal)?;
    let mut tx = store.begin().await?;
    let done = sqlx::query(
        "UPDATE pay_inputs SET date = ?, kind = ?, amount_cents = ?, note = ?, updated_at = ?
         WHERE organization_id = ? AND id = ? AND status = 'submitted'",
    )
    .bind(after.date)
    .bind(kind)
    .bind(after.amount.map(|c| c.0))
    .bind(&after.note)
    .bind(after.updated_at)
    .bind(actor.organization_id)
    .bind(id)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    if done.rows_affected() == 0 {
        return Err(Error::Conflict(
            "pay input changed; reload and retry".into(),
        ));
    }
    audit::record(
        &mut tx,
        actor,
        "update",
        ENTITY,
        id,
        Some(&before),
        Some(&after),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(after)
}

/// Approves a submitted input (`PayManage`). Emits `pay_input.approved`.
pub async fn approve_pay_input(store: &Store, actor: &Actor, id: Uuid) -> Result<PayInput> {
    decide(store, actor, id, InputStatus::Approved).await
}

/// Rejects a submitted input (`PayManage`). A rejected input is never paid.
pub async fn reject_pay_input(store: &Store, actor: &Actor, id: Uuid) -> Result<PayInput> {
    decide(store, actor, id, InputStatus::Rejected).await
}

async fn decide(store: &Store, actor: &Actor, id: Uuid, to: InputStatus) -> Result<PayInput> {
    actor.require(Permission::PayManage)?;
    let before = load(store, actor, id).await?;
    if before.status != InputStatus::Submitted {
        return Err(Error::Conflict(format!(
            "pay input is {}; only submitted inputs can be decided",
            before.status.as_str()
        )));
    }
    let t = now();
    let mut after = before.clone();
    after.status = to;
    after.decided_by = Some(actor.user_id);
    after.decided_at = Some(t);
    after.updated_at = t;
    let org = actor.organization_id;
    let mut tx = store.begin().await?;
    let done = sqlx::query(
        "UPDATE pay_inputs SET status = ?, decided_by = ?, decided_at = ?, updated_at = ?
         WHERE organization_id = ? AND id = ? AND status = 'submitted'",
    )
    .bind(to.as_str())
    .bind(actor.user_id)
    .bind(t)
    .bind(t)
    .bind(org)
    .bind(id)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    if done.rows_affected() == 0 {
        return Err(Error::Conflict(
            "pay input changed; reload and retry".into(),
        ));
    }
    let action = if to == InputStatus::Approved {
        "approve"
    } else {
        "reject"
    };
    audit::record(
        &mut tx,
        actor,
        action,
        ENTITY,
        id,
        Some(&before),
        Some(&after),
    )
    .await?;
    if to == InputStatus::Approved {
        webhooks::emit(
            &mut tx,
            org,
            EVENT_APPROVED,
            serde_json::json!({
                "id": id,
                "worker_id": after.worker_id,
                "date": after.date,
                "type": after.kind.type_name(),
            }),
        )
        .await?;
    }
    tx.commit().await.map_err(db_err)?;
    Ok(after)
}

/// Lists inputs, newest date first. `PayRead` sees any worker; anyone else may list only their
/// own worker's inputs (`filter.worker_id` must be their own).
pub async fn list_pay_inputs(
    store: &Store,
    actor: &Actor,
    filter: &PayInputFilter,
) -> Result<Vec<PayInput>> {
    match filter.worker_id {
        Some(w) if actor.is_self(w) => {}
        _ => actor.require(Permission::PayRead)?,
    }
    let status = filter.status.map(InputStatus::as_str);
    let rows = sqlx::query_as::<_, Row>(sqlx::AssertSqlSafe(format!(
        "SELECT {COLS} FROM pay_inputs
         WHERE organization_id = ?
           AND (? IS NULL OR worker_id = ?)
           AND (? IS NULL OR date >= ?)
           AND (? IS NULL OR date <= ?)
           AND (? IS NULL OR status = ?)
         ORDER BY date DESC, created_at DESC, id"
    )))
    .bind(actor.organization_id)
    .bind(filter.worker_id)
    .bind(filter.worker_id)
    .bind(filter.from)
    .bind(filter.from)
    .bind(filter.to)
    .bind(filter.to)
    .bind(status)
    .bind(status)
    .fetch_all(&store.pool)
    .await
    .map_err(db_err)?;
    rows.into_iter().map(Row::into_input).collect()
}

/// `GET /me/pay-inputs`: the signed-in account's own inputs.
pub async fn list_my_pay_inputs(
    store: &Store,
    actor: &Actor,
    from: Option<NaiveDate>,
    to: Option<NaiveDate>,
    status: Option<InputStatus>,
) -> Result<Vec<PayInput>> {
    let worker_id = actor
        .worker_id
        .ok_or_else(|| Error::Forbidden("no worker record is linked to this account".into()))?;
    list_pay_inputs(
        store,
        actor,
        &PayInputFilter {
            worker_id: Some(worker_id),
            from,
            to,
            status,
        },
    )
    .await
}

/// Approved inputs for one worker whose date falls in `from..=to`, oldest first. For pay runs (WP-404).
/// No actor: the caller has already checked `PayRead` (or runs as the system). Scoped to `org`.
pub async fn approved_for_period(
    store: &Store,
    org: Uuid,
    worker_id: Uuid,
    from: NaiveDate,
    to: NaiveDate,
) -> Result<Vec<PayInput>> {
    let rows = sqlx::query_as::<_, Row>(sqlx::AssertSqlSafe(format!(
        "SELECT {COLS} FROM pay_inputs
         WHERE organization_id = ? AND worker_id = ? AND status = 'approved'
           AND date >= ? AND date <= ?
         ORDER BY date, created_at, id"
    )))
    .bind(org)
    .bind(worker_id)
    .bind(from)
    .bind(to)
    .fetch_all(&store.pool)
    .await
    .map_err(db_err)?;
    rows.into_iter().map(Row::into_input).collect()
}

/// Marks approved inputs as included in a pay run (WP-404), inside the caller's transaction.
/// Fails with 409 if any id is not an approved input of `org`; the caller's transaction then rolls back.
/// Writes no audit row here: the pay run's own transaction audits the run.
pub async fn mark_included_in_tx(
    tx: &mut Tx,
    org: Uuid,
    ids: &[Uuid],
    pay_run_id: Uuid,
) -> Result<()> {
    let t = now();
    for id in ids {
        let done = sqlx::query(
            "UPDATE pay_inputs SET status = 'included', pay_run_id = ?, updated_at = ?
             WHERE organization_id = ? AND id = ? AND status = 'approved'",
        )
        .bind(pay_run_id)
        .bind(t)
        .bind(org)
        .bind(id)
        .execute(&mut **tx)
        .await
        .map_err(db_err)?;
        if done.rows_affected() != 1 {
            return Err(Error::Conflict(format!("pay input {id} is not approved")));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agreements::{create_agreement, list_agreements};
    use crate::audit::{AuditQuery, list_page as audit_list};
    use crate::db::Page;
    use crate::organization::{create_legal_employer, create_work_location};
    use crate::testing::{actor_with, setup};
    use crate::users::{NewUser, authenticate, create_token, create_user};
    use crate::workers::create_worker;
    use hrms_core::agreements::{CommissionBase, NewAgreement, PayLineInput};
    use hrms_core::auth::{AccessRole, ActorType};
    use hrms_core::organization::{Address, NewLegalEmployer, NewWorkLocation};
    use hrms_core::workers::{FlsaStatus, NewWorker, WorkerStatus, WorkerType};

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    fn commission_line() -> PayLineInput {
        PayLineInput {
            role_id: None,
            basis: PayBasis::Commission,
            amount: Cents(0),
            unit_label: None,
            commission_bps: Some(1000),
            commission_base: Some(CommissionBase::Booked),
            draw: None,
            overtime_eligible: false,
            description: None,
        }
    }

    fn unit_line() -> PayLineInput {
        PayLineInput {
            role_id: None,
            basis: PayBasis::PerUnit,
            amount: Cents(2500),
            unit_label: Some("class".into()),
            commission_bps: None,
            commission_base: None,
            draw: None,
            overtime_eligible: false,
            description: None,
        }
    }

    fn bonus(cents: i64, discretionary: bool) -> (InputKind, Option<Cents>) {
        (InputKind::Bonus { discretionary }, Some(Cents(cents)))
    }

    fn new_input(
        worker_id: Uuid,
        date: NaiveDate,
        kind: InputKind,
        amount: Option<Cents>,
    ) -> NewPayInput {
        NewPayInput {
            worker_id,
            date,
            kind,
            amount,
            note: None,
        }
    }

    fn units(quantity: i64) -> InputKind {
        InputKind::Units {
            role_id: None,
            quantity,
            unit_label: "class".into(),
        }
    }

    /// Owner's org with an employer, a location, and one employee at that location.
    async fn fixture(store: &Store, owner: &Actor) -> Uuid {
        let employer = create_legal_employer(
            store,
            owner,
            NewLegalEmployer {
                name: format!("Studio LLC {}", new_id()),
                ein: None,
                address: addr(),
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
                address: addr(),
                time_zone: "America/New_York".into(),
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
                legal_employer_id: employer.id,
                home_location_id: Some(location.id),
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

    fn addr() -> Address {
        Address {
            line1: "1 Main St".into(),
            line2: None,
            city: "Orlando".into(),
            state: "FL".into(),
            postal_code: "32801".into(),
        }
    }

    /// A user linked to `worker_id` with the employee role (self-service).
    async fn worker_actor(store: &Store, owner: &Actor, worker_id: Uuid) -> Actor {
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
        let t = create_token(store, owner, u.id, "test", ActorType::User)
            .await
            .unwrap();
        authenticate(store, &t).await.unwrap()
    }

    #[tokio::test]
    async fn create_get_list_with_audit_and_event() {
        let (store, owner) = setup().await;
        let worker = fixture(&store, &owner).await;
        let (kind, amount) = bonus(10_000, false);
        let p = create_pay_input(
            &store,
            &owner,
            new_input(worker, d(2026, 3, 2), kind, amount),
        )
        .await
        .unwrap();
        assert_eq!(p.status, InputStatus::Submitted);
        assert_eq!(p.created_by, owner.user_id);
        assert_eq!(p.amount, Some(Cents(10_000)));

        let listed = list_pay_inputs(&store, &owner, &PayInputFilter::default())
            .await
            .unwrap();
        assert_eq!(listed, vec![p.clone()]);

        let log = audit_list(
            &store,
            &owner,
            &AuditQuery {
                entity_id: Some(p.id),
                ..Default::default()
            },
            Page {
                limit: 100,
                offset: 0,
            },
        )
        .await
        .unwrap()
        .0;
        assert_eq!(
            log.iter().map(|l| l.action.as_str()).collect::<Vec<_>>(),
            ["create"]
        );
    }

    #[tokio::test]
    async fn validation_failures_are_rejected_before_writing() {
        let (store, owner) = setup().await;
        let worker = fixture(&store, &owner).await;
        let r = create_pay_input(
            &store,
            &owner,
            new_input(worker, d(2026, 3, 2), units(0), None),
        )
        .await;
        assert!(matches!(r, Err(Error::Validation(ref e)) if e[0].field == "quantity"));
        // Unknown worker is a field error on worker_id, not a 404.
        let r = create_pay_input(
            &store,
            &owner,
            new_input(new_id(), d(2026, 3, 2), units(1), None),
        )
        .await;
        assert!(matches!(r, Err(Error::Validation(ref e)) if e[0].field == "worker_id"));
        assert!(
            list_pay_inputs(&store, &owner, &PayInputFilter::default())
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn commission_sale_needs_a_commission_line_on_that_date() {
        let (store, owner) = setup().await;
        let worker = fixture(&store, &owner).await;
        let sale = InputKind::CommissionSale {
            basis: CommissionBase::Booked,
            revenue: Cents(250_000),
            reference: "BK-1".into(),
        };
        // No agreement at all.
        let r = create_pay_input(
            &store,
            &owner,
            new_input(worker, d(2026, 3, 2), sale.clone(), None),
        )
        .await;
        assert!(matches!(r, Err(Error::Validation(ref e)) if e[0].field == "kind"));

        // An agreement with only a unit line is still not enough.
        create_agreement(
            &store,
            &owner,
            worker,
            NewAgreement {
                effective_date: d(2026, 1, 1),
                lines: vec![unit_line()],
                notes: None,
            },
        )
        .await
        .unwrap();
        let r = create_pay_input(
            &store,
            &owner,
            new_input(worker, d(2026, 3, 2), sale.clone(), None),
        )
        .await;
        assert!(matches!(r, Err(Error::Validation(ref e)) if e[0].field == "kind"));

        // A commission line from 2026-03-01 covers a sale on 2026-03-02, but not one dated before it.
        create_agreement(
            &store,
            &owner,
            worker,
            NewAgreement {
                effective_date: d(2026, 3, 1),
                lines: vec![commission_line()],
                notes: None,
            },
        )
        .await
        .unwrap();
        assert_eq!(
            list_agreements(&store, &owner, worker).await.unwrap().len(),
            2
        );
        assert!(
            create_pay_input(
                &store,
                &owner,
                new_input(worker, d(2026, 3, 2), sale.clone(), None),
            )
            .await
            .is_ok()
        );
        assert!(matches!(
            create_pay_input(
                &store,
                &owner,
                new_input(worker, d(2026, 2, 28), sale, None)
            )
            .await,
            Err(Error::Validation(_))
        ));
    }

    #[tokio::test]
    async fn permissions_enforced() {
        let (store, owner) = setup().await;
        let worker = fixture(&store, &owner).await;
        let manager = actor_with(&store, &owner, &[AccessRole::Manager]).await;
        let (kind, amount) = bonus(100, false);
        assert!(matches!(
            create_pay_input(
                &store,
                &manager,
                new_input(worker, d(2026, 3, 2), kind, amount)
            )
            .await,
            Err(Error::Forbidden(_))
        ));
        assert!(matches!(
            list_pay_inputs(&store, &manager, &PayInputFilter::default()).await,
            Err(Error::Forbidden(_))
        ));
    }

    #[tokio::test]
    async fn self_units_submit_and_owner_approves() {
        let (store, owner) = setup().await;
        let worker = fixture(&store, &owner).await;
        let me = worker_actor(&store, &owner, worker).await;
        let p = create_my_pay_input(
            &store,
            &me,
            NewMyPayInput {
                date: d(2026, 3, 2),
                kind: units(4),
                amount: None,
                note: None,
            },
        )
        .await
        .unwrap();
        assert_eq!(p.worker_id, worker);
        assert_eq!(p.status, InputStatus::Submitted);

        // The worker cannot approve, and cannot file a bonus for themself.
        assert!(matches!(
            approve_pay_input(&store, &me, p.id).await,
            Err(Error::Forbidden(_))
        ));
        let (kind, amount) = bonus(500, false);
        assert!(matches!(
            create_pay_input(&store, &me, new_input(worker, d(2026, 3, 2), kind, amount)).await,
            Err(Error::Forbidden(_))
        ));

        let a = approve_pay_input(&store, &owner, p.id).await.unwrap();
        assert_eq!(a.status, InputStatus::Approved);
        assert_eq!(a.decided_by, Some(owner.user_id));
        assert!(a.decided_at.is_some());
    }

    #[tokio::test]
    async fn no_worker_record_means_no_self_service() {
        let (store, owner) = setup().await;
        let nobody = actor_with(&store, &owner, &[AccessRole::Employee]).await;
        assert!(matches!(
            create_my_pay_input(
                &store,
                &nobody,
                NewMyPayInput {
                    date: d(2026, 3, 2),
                    kind: units(1),
                    amount: None,
                    note: None,
                },
            )
            .await,
            Err(Error::Forbidden(_))
        ));
        assert!(matches!(
            list_my_pay_inputs(&store, &nobody, None, None, None).await,
            Err(Error::Forbidden(_))
        ));
    }

    #[tokio::test]
    async fn edit_only_while_submitted() {
        let (store, owner) = setup().await;
        let worker = fixture(&store, &owner).await;
        let (kind, amount) = bonus(1_000, false);
        let p = create_pay_input(
            &store,
            &owner,
            new_input(worker, d(2026, 3, 2), kind, amount),
        )
        .await
        .unwrap();
        let edited = update_pay_input(
            &store,
            &owner,
            p.id,
            UpdatePayInput {
                amount: Some(Some(Cents(1_500))),
                note: Some(Some("spot award".into())),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(edited.amount, Some(Cents(1_500)));
        assert_eq!(edited.note.as_deref(), Some("spot award"));

        // A bonus cannot take a discretionary flag without a note.
        let bad = update_pay_input(
            &store,
            &owner,
            p.id,
            UpdatePayInput {
                kind: Some(InputKind::Bonus {
                    discretionary: true,
                }),
                note: Some(None),
                ..Default::default()
            },
        )
        .await;
        assert!(matches!(bad, Err(Error::Validation(_))));

        approve_pay_input(&store, &owner, p.id).await.unwrap();
        assert!(matches!(
            update_pay_input(
                &store,
                &owner,
                p.id,
                UpdatePayInput {
                    date: Some(d(2026, 3, 9)),
                    ..Default::default()
                },
            )
            .await,
            Err(Error::Conflict(_))
        ));
        assert!(matches!(
            reject_pay_input(&store, &owner, p.id).await,
            Err(Error::Conflict(_))
        ));
    }

    #[tokio::test]
    async fn other_organizations_are_invisible() {
        let (store, owner) = setup().await;
        let worker = fixture(&store, &owner).await;
        let (kind, amount) = bonus(100, false);
        let p = create_pay_input(
            &store,
            &owner,
            new_input(worker, d(2026, 3, 2), kind, amount),
        )
        .await
        .unwrap();
        let other = Actor {
            organization_id: new_id(),
            ..owner.clone()
        };
        assert!(matches!(
            approve_pay_input(&store, &other, p.id).await,
            Err(Error::NotFound(_))
        ));
        assert!(
            list_pay_inputs(&store, &other, &PayInputFilter::default())
                .await
                .unwrap()
                .is_empty()
        );
        assert!(
            approved_for_period(
                &store,
                other.organization_id,
                worker,
                d(2026, 1, 1),
                d(2026, 12, 31)
            )
            .await
            .unwrap()
            .is_empty()
        );
    }

    #[tokio::test]
    async fn approved_for_period_filters_dates_and_status() {
        let (store, owner) = setup().await;
        let worker = fixture(&store, &owner).await;
        let org = owner.organization_id;
        let mut ids = Vec::new();
        for (day, kind_amount) in [
            (d(2026, 2, 28), bonus(100, false)),
            (d(2026, 3, 1), bonus(200, false)),
            (d(2026, 3, 15), bonus(300, false)),
            (d(2026, 3, 16), bonus(400, false)),
        ] {
            let p = create_pay_input(
                &store,
                &owner,
                new_input(worker, day, kind_amount.0, kind_amount.1),
            )
            .await
            .unwrap();
            ids.push(p.id);
        }
        // 2/28 and 3/15 approved; 3/1 rejected; 3/16 left submitted.
        approve_pay_input(&store, &owner, ids[0]).await.unwrap();
        approve_pay_input(&store, &owner, ids[2]).await.unwrap();
        reject_pay_input(&store, &owner, ids[1]).await.unwrap();

        let got = approved_for_period(&store, org, worker, d(2026, 3, 1), d(2026, 3, 15))
            .await
            .unwrap();
        // Inclusive bounds; the rejected 3/1 input and the submitted 3/16 input are excluded.
        assert_eq!(got.iter().map(|p| p.id).collect::<Vec<_>>(), vec![ids[2]]);
    }

    #[tokio::test]
    async fn mark_included_moves_approved_to_included_in_the_callers_transaction() {
        let (store, owner) = setup().await;
        let worker = fixture(&store, &owner).await;
        let org = owner.organization_id;
        let p = create_pay_input(
            &store,
            &owner,
            new_input(worker, d(2026, 3, 2), units(2), None),
        )
        .await
        .unwrap();
        approve_pay_input(&store, &owner, p.id).await.unwrap();
        let run = new_id();

        let mut tx = store.begin().await.unwrap();
        mark_included_in_tx(&mut tx, org, &[p.id], run)
            .await
            .unwrap();
        tx.commit().await.unwrap();

        let got = list_pay_inputs(&store, &owner, &PayInputFilter::default())
            .await
            .unwrap();
        assert_eq!(got[0].status, InputStatus::Included);
        assert_eq!(got[0].pay_run_id, Some(run));
        assert!(
            approved_for_period(&store, org, worker, d(2026, 1, 1), d(2026, 12, 31))
                .await
                .unwrap()
                .is_empty()
        );

        // Including again (or a submitted input) is refused and the transaction rolls back.
        let mut tx = store.begin().await.unwrap();
        assert!(matches!(
            mark_included_in_tx(&mut tx, org, &[p.id], run).await,
            Err(Error::Conflict(_))
        ));
        drop(tx);
    }

    #[tokio::test]
    async fn my_list_is_scoped_to_own_worker() {
        let (store, owner) = setup().await;
        let worker = fixture(&store, &owner).await;
        let other_worker = fixture(&store, &owner).await;
        let me = worker_actor(&store, &owner, worker).await;
        create_pay_input(
            &store,
            &owner,
            new_input(other_worker, d(2026, 3, 2), units(1), None),
        )
        .await
        .unwrap();
        create_my_pay_input(
            &store,
            &me,
            NewMyPayInput {
                date: d(2026, 3, 3),
                kind: units(2),
                amount: None,
                note: None,
            },
        )
        .await
        .unwrap();
        let mine = list_my_pay_inputs(&store, &me, None, None, None)
            .await
            .unwrap();
        assert_eq!(mine.len(), 1);
        assert_eq!(mine[0].worker_id, worker);
        // A worker cannot widen the filter to someone else's inputs.
        assert!(matches!(
            list_pay_inputs(
                &store,
                &me,
                &PayInputFilter {
                    worker_id: Some(other_worker),
                    ..Default::default()
                },
            )
            .await,
            Err(Error::Forbidden(_))
        ));
    }
}
