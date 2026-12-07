//! Contractor payments (PRL-5, WP-407). Records payments to contractors, marks the approved work logs they cover
//! as paid (WP-308), and totals each worker's 1099-NEC amounts for WP-408.
//! `PayManage` records and voids; `PayRead` reads; a contractor reads their own payments.
use chrono::{DateTime, NaiveDate, Utc};
use hrms_core::auth::{Actor, Permission};
use hrms_core::contractor_payments::*;
use hrms_core::ids::new_id;
use hrms_core::money::Cents;
use hrms_core::work_logs::WorkLogStatus;
use hrms_core::workers::WorkerType;
use hrms_core::{Error, FieldError, Result};
use serde_json::json;
use sqlx::sqlite::SqliteConnection;
use uuid::Uuid;

use crate::Store;
use crate::audit;
use crate::db::{Tx, db_err, now};
use crate::webhooks::emit;
use crate::work_logs::mark_paid_in_tx;

const PAYMENT: &str = "contractor_payment";

#[derive(sqlx::FromRow)]
struct PaymentRow {
    id: Uuid,
    organization_id: Uuid,
    worker_id: Uuid,
    legal_employer_id: Uuid,
    paid_on: NaiveDate,
    amount_cents: i64,
    method: String,
    reference: Option<String>,
    memo: Option<String>,
    work_log_ids: String,
    event_ids: String,
    reportable_1099: bool,
    voided: bool,
    void_reason: Option<String>,
    created_by: Uuid,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

/// Decodes a JSON array of ids stored in a TEXT column.
fn parse_ids(s: &str) -> Result<Vec<Uuid>> {
    serde_json::from_str(s).map_err(Error::internal)
}

impl PaymentRow {
    fn into_payment(self) -> Result<ContractorPayment> {
        let method = Method::parse(&self.method).ok_or_else(|| {
            Error::internal(format!(
                "contractor_payments.method has bad value {:?}",
                self.method
            ))
        })?;
        Ok(ContractorPayment {
            id: self.id,
            organization_id: self.organization_id,
            worker_id: self.worker_id,
            legal_employer_id: self.legal_employer_id,
            paid_on: self.paid_on,
            amount: Cents(self.amount_cents),
            method,
            reference: self.reference,
            memo: self.memo,
            work_log_ids: parse_ids(&self.work_log_ids)?,
            event_ids: parse_ids(&self.event_ids)?,
            reportable_1099: self.reportable_1099,
            voided: self.voided,
            void_reason: self.void_reason,
            created_by: self.created_by,
            created_at: self.created_at,
            updated_at: self.updated_at,
        })
    }
}

const COLS: &str = "id, organization_id, worker_id, legal_employer_id, paid_on, amount_cents, method, reference, memo, work_log_ids, event_ids, reportable_1099, voided, void_reason, created_by, created_at, updated_at";

async fn load(conn: &mut SqliteConnection, org: Uuid, id: Uuid) -> Result<ContractorPayment> {
    sqlx::query_as::<_, PaymentRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {COLS} FROM contractor_payments WHERE organization_id = ? AND id = ?"
    )))
    .bind(org)
    .bind(id)
    .fetch_optional(conn)
    .await
    .map_err(db_err)?
    .ok_or(Error::NotFound(PAYMENT))?
    .into_payment()
}

fn field_error(field: &str, message: &str) -> Error {
    Error::Validation(vec![FieldError::new(field, message)])
}

/// Trims free text and turns blank into absent.
fn clean(text: Option<String>) -> Option<String> {
    text.map(|t| t.trim().to_string()).filter(|t| !t.is_empty())
}

/// Drops repeated ids, keeping the first occurrence in order.
fn dedupe(ids: &[Uuid]) -> Vec<Uuid> {
    let mut out: Vec<Uuid> = Vec::with_capacity(ids.len());
    for id in ids {
        if !out.contains(id) {
            out.push(*id);
        }
    }
    out
}

/// The worker must exist in this organization and be a contractor (employees are never paid this way).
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

/// The paying legal employer must exist in this organization.
async fn require_legal_employer(tx: &mut Tx, org: Uuid, employer_id: Uuid) -> Result<()> {
    let found: Option<(i64,)> =
        sqlx::query_as("SELECT 1 FROM legal_employers WHERE organization_id = ? AND id = ?")
            .bind(org)
            .bind(employer_id)
            .fetch_optional(&mut **tx)
            .await
            .map_err(db_err)?;
    found
        .map(|_| ())
        .ok_or_else(|| field_error("legal_employer_id", "does not exist"))
}

/// Every listed work log must be this worker's and `approved`. All problems are reported together.
async fn require_approved_logs(
    tx: &mut Tx,
    org: Uuid,
    worker_id: Uuid,
    ids: &[Uuid],
) -> Result<()> {
    let mut errors = Vec::new();
    for id in ids {
        let row: Option<(Uuid, String)> = sqlx::query_as(
            "SELECT worker_id, status FROM work_logs WHERE organization_id = ? AND id = ?",
        )
        .bind(org)
        .bind(id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(db_err)?;
        match row {
            None => errors.push(FieldError::new(
                "work_log_ids",
                format!("{id} does not exist"),
            )),
            Some((w, _)) if w != worker_id => errors.push(FieldError::new(
                "work_log_ids",
                format!("{id} belongs to another worker"),
            )),
            Some((_, status)) if status != WorkLogStatus::Approved.as_str() => {
                errors.push(FieldError::new(
                    "work_log_ids",
                    format!("{id} is {status}; only approved work logs can be paid"),
                ))
            }
            Some(_) => {}
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(Error::Validation(errors))
    }
}

/// Records a payment to a contractor (`PayManage`). In one transaction it checks the worker, the paying entity
/// and the work logs, marks those logs paid, and audits the payment. Any failure records nothing.
/// Emits `contractor_payment.recorded`.
pub async fn record_contractor_payment(
    store: &Store,
    actor: &Actor,
    mut input: NewContractorPayment,
) -> Result<ContractorPayment> {
    actor.require(Permission::PayManage)?;
    input.reference = clean(input.reference);
    input.memo = clean(input.memo);
    validate_new_payment(&input, now().date_naive())?;
    let org = actor.organization_id;
    let t = now();
    let p = ContractorPayment {
        id: new_id(),
        organization_id: org,
        worker_id: input.worker_id,
        legal_employer_id: input.legal_employer_id,
        paid_on: input.paid_on,
        amount: input.amount,
        method: input.method,
        reference: input.reference,
        memo: input.memo,
        work_log_ids: dedupe(&input.work_log_ids),
        event_ids: dedupe(&input.event_ids),
        reportable_1099: reportable_for(input.method, input.reportable_1099),
        voided: false,
        void_reason: None,
        created_by: actor.user_id,
        created_at: t,
        updated_at: t,
    };
    let mut tx = store.begin().await?;
    require_contractor(&mut tx, org, p.worker_id).await?;
    require_legal_employer(&mut tx, org, p.legal_employer_id).await?;
    require_approved_logs(&mut tx, org, p.worker_id, &p.work_log_ids).await?;
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "INSERT INTO contractor_payments ({COLS}) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"
    )))
    .bind(p.id)
    .bind(p.organization_id)
    .bind(p.worker_id)
    .bind(p.legal_employer_id)
    .bind(p.paid_on)
    .bind(p.amount.0)
    .bind(p.method.as_str())
    .bind(&p.reference)
    .bind(&p.memo)
    .bind(json!(p.work_log_ids).to_string())
    .bind(json!(p.event_ids).to_string())
    .bind(p.reportable_1099)
    .bind(p.voided)
    .bind(&p.void_reason)
    .bind(p.created_by)
    .bind(p.created_at)
    .bind(p.updated_at)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    mark_paid_in_tx(&mut tx, org, &p.work_log_ids, p.id).await?;
    audit::record(
        &mut tx,
        actor,
        "create",
        PAYMENT,
        p.id,
        None::<&ContractorPayment>,
        Some(&p),
    )
    .await?;
    emit(
        &mut tx,
        org,
        "contractor_payment.recorded",
        json!({ "id": p.id, "worker_id": p.worker_id, "paid_on": p.paid_on, "amount": p.amount.0 }),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(p)
}

/// Reads one payment. Allowed: `PayRead`, or the contractor it was paid to (self).
pub async fn get_contractor_payment(
    store: &Store,
    actor: &Actor,
    id: Uuid,
) -> Result<ContractorPayment> {
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    let p = load(&mut conn, actor.organization_id, id).await?;
    if !actor.is_self(p.worker_id) {
        actor.require(Permission::PayRead)?;
    }
    Ok(p)
}

/// Lists payments, newest first. With `PayRead` the filter applies as given. Without it, the caller sees only
/// their own payments: a filter for another worker is refused, and a caller with no linked worker gets [].
pub async fn list_contractor_payments(
    store: &Store,
    actor: &Actor,
    filter: &ContractorPaymentFilter,
) -> Result<Vec<ContractorPayment>> {
    let worker_id = if actor.has(Permission::PayRead) {
        filter.worker_id
    } else {
        if filter.worker_id.is_some_and(|w| !actor.is_self(w)) {
            return Err(Error::Forbidden(Permission::PayRead.as_str().into()));
        }
        match actor.worker_id {
            Some(w) => Some(w),
            None => return Ok(vec![]),
        }
    };
    let rows = sqlx::query_as::<_, PaymentRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {COLS} FROM contractor_payments
         WHERE organization_id = ?
           AND (? IS NULL OR worker_id = ?)
           AND (? IS NULL OR paid_on >= ?)
           AND (? IS NULL OR paid_on <= ?)
         ORDER BY paid_on DESC, created_at DESC, id DESC"
    )))
    .bind(actor.organization_id)
    .bind(worker_id)
    .bind(worker_id)
    .bind(filter.from)
    .bind(filter.from)
    .bind(filter.to)
    .bind(filter.to)
    .fetch_all(&store.pool)
    .await
    .map_err(db_err)?;
    rows.into_iter().map(PaymentRow::into_payment).collect()
}

/// The signed-in contractor's own payments (`GET /me/payments`). Empty when no worker is linked.
pub async fn list_my_contractor_payments(
    store: &Store,
    actor: &Actor,
    filter: &ContractorPaymentFilter,
) -> Result<Vec<ContractorPayment>> {
    let Some(worker_id) = actor.worker_id else {
        return Ok(vec![]);
    };
    let own = ContractorPaymentFilter {
        worker_id: Some(worker_id),
        ..filter.clone()
    };
    list_contractor_payments(store, actor, &own).await
}

/// Voids a payment (`PayManage`). A reason is required, and a payment can be voided once. The work logs it
/// marked paid stay paid: voiding corrects the record of the payment, not the logs. Emits nothing.
pub async fn void_contractor_payment(
    store: &Store,
    actor: &Actor,
    id: Uuid,
    input: VoidContractorPayment,
) -> Result<ContractorPayment> {
    actor.require(Permission::PayManage)?;
    let reason = clean(input.reason);
    validate_void_reason(reason.as_deref())?;
    let org = actor.organization_id;
    let mut tx = store.begin().await?;
    let before = load(&mut tx, org, id).await?;
    if before.voided {
        return Err(Error::Conflict(
            "contractor payment is already voided".into(),
        ));
    }
    let t = now();
    let mut after = before.clone();
    after.voided = true;
    after.void_reason = reason;
    after.updated_at = t;
    let res = sqlx::query(
        "UPDATE contractor_payments SET voided = 1, void_reason = ?, updated_at = ?
         WHERE organization_id = ? AND id = ? AND voided = 0",
    )
    .bind(&after.void_reason)
    .bind(t)
    .bind(org)
    .bind(id)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    if res.rows_affected() != 1 {
        return Err(Error::Conflict(
            "contractor payment was voided while you were voiding it".into(),
        ));
    }
    audit::record(
        &mut tx,
        actor,
        "void",
        PAYMENT,
        id,
        Some(&before),
        Some(&after),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(after)
}

/// Per-worker payment totals for one paying entity and calendar year, for the 1099-NEC export (WP-408).
/// Voided payments are excluded. Returns `(worker_id, reportable, all)`: `reportable` sums payments with
/// `reportable_1099`, and `all` sums every non-voided payment. Ordered by worker id.
/// No permission check: the caller (WP-408) checks its own permission.
pub async fn totals_by_worker(
    store: &Store,
    organization_id: Uuid,
    legal_employer_id: Uuid,
    year: i32,
) -> Result<Vec<(Uuid, Cents, Cents)>> {
    let bad_year = || field_error("year", "is not a valid year");
    let from = NaiveDate::from_ymd_opt(year, 1, 1).ok_or_else(bad_year)?;
    let to = NaiveDate::from_ymd_opt(year, 12, 31).ok_or_else(bad_year)?;
    let rows: Vec<(Uuid, i64, i64)> = sqlx::query_as(
        "SELECT worker_id,
                COALESCE(SUM(CASE WHEN reportable_1099 = 1 THEN amount_cents ELSE 0 END), 0),
                COALESCE(SUM(amount_cents), 0)
         FROM contractor_payments
         WHERE organization_id = ? AND legal_employer_id = ? AND voided = 0
           AND paid_on >= ? AND paid_on <= ?
         GROUP BY worker_id
         ORDER BY worker_id",
    )
    .bind(organization_id)
    .bind(legal_employer_id)
    .bind(from)
    .bind(to)
    .fetch_all(&store.pool)
    .await
    .map_err(db_err)?;
    Ok(rows
        .into_iter()
        .map(|(w, reportable, all)| (w, Cents(reportable), Cents(all)))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{actor_with, bootstrap, setup};
    use crate::users::{NewUser, authenticate, create_token, create_user};
    use crate::work_logs::{approve_work_log, submit_work_log};
    use hrms_core::auth::{AccessRole, ActorType};
    use hrms_core::ids::new_id as nid;
    use hrms_core::organization::{Address, NewLegalEmployer};
    use hrms_core::time::Minutes;
    use hrms_core::work_logs::{NewWorkLog, WorkLogDecision};
    use hrms_core::workers::{ContractorEntity, FlsaStatus, NewWorker, WorkerStatus};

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
                email: format!("{}@test.dev", nid()),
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

    fn paid_on() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 11, 20).unwrap()
    }

    fn payment(
        worker_id: Uuid,
        employer_id: Uuid,
        cents: i64,
        method: Method,
    ) -> NewContractorPayment {
        NewContractorPayment {
            worker_id,
            legal_employer_id: employer_id,
            paid_on: paid_on(),
            amount: Cents(cents),
            method,
            reference: None,
            memo: None,
            work_log_ids: vec![],
            event_ids: vec![],
            reportable_1099: None,
        }
    }

    /// Submits a work log for `worker_id` and has the owner approve it.
    async fn approved_log(store: &Store, owner: &Actor, worker_id: Uuid) -> Uuid {
        let log = submit_work_log(
            store,
            owner,
            NewWorkLog {
                worker_id,
                work_date: paid_on(),
                role_id: None,
                shift_id: None,
                event_id: None,
                description: "Mural install".into(),
                quantity: None,
                minutes: Some(Minutes(240)),
                amount: None,
            },
        )
        .await
        .unwrap();
        approve_work_log(store, owner, log.id, WorkLogDecision::default())
            .await
            .unwrap();
        log.id
    }

    fn fields(r: Result<ContractorPayment>) -> Vec<String> {
        match r {
            Err(Error::Validation(errs)) => errs.into_iter().map(|e| e.field).collect(),
            other => panic!("expected validation error, got {other:?}"),
        }
    }

    async fn count(store: &Store, sql: &str) -> i64 {
        sqlx::query_scalar(sqlx::AssertSqlSafe(sql.to_string()))
            .fetch_one(&store.pool)
            .await
            .unwrap()
    }

    async fn webhook_count(store: &Store, event: &str) -> i64 {
        sqlx::query_scalar("SELECT COUNT(*) FROM webhook_events WHERE event = ?")
            .bind(event)
            .fetch_one(&store.pool)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn employee_cannot_be_paid() {
        let (store, owner) = setup().await;
        let e = employer(&store, &owner).await;
        let emp = worker(&store, &owner, e, WorkerType::Employee).await;
        let r = record_contractor_payment(&store, &owner, payment(emp, e, 5000, Method::Ach)).await;
        assert_eq!(fields(r), vec!["worker_id"]);
        assert_eq!(
            count(&store, "SELECT COUNT(*) FROM contractor_payments").await,
            0
        );
    }

    #[tokio::test]
    async fn unknown_worker_and_employer_are_validation_errors() {
        let (store, owner) = setup().await;
        let e = employer(&store, &owner).await;
        let c = worker(&store, &owner, e, WorkerType::Contractor).await;
        let r =
            record_contractor_payment(&store, &owner, payment(nid(), e, 5000, Method::Ach)).await;
        assert_eq!(fields(r), vec!["worker_id"]);
        let r =
            record_contractor_payment(&store, &owner, payment(c, nid(), 5000, Method::Ach)).await;
        assert_eq!(fields(r), vec!["legal_employer_id"]);
    }

    #[tokio::test]
    async fn card_is_never_reportable_and_others_default_to_reportable() {
        let (store, owner) = setup().await;
        let e = employer(&store, &owner).await;
        let c = worker(&store, &owner, e, WorkerType::Contractor).await;
        let ach = record_contractor_payment(&store, &owner, payment(c, e, 5000, Method::Ach))
            .await
            .unwrap();
        assert!(ach.reportable_1099);
        let mut card = payment(c, e, 6000, Method::Card);
        card.reportable_1099 = Some(true);
        let card = record_contractor_payment(&store, &owner, card)
            .await
            .unwrap();
        assert!(!card.reportable_1099);
        let mut reimb = payment(c, e, 700, Method::Cash);
        reimb.reportable_1099 = Some(false);
        let reimb = record_contractor_payment(&store, &owner, reimb)
            .await
            .unwrap();
        assert!(!reimb.reportable_1099);
    }

    #[tokio::test]
    async fn record_marks_logs_paid_audits_and_emits() {
        let (store, owner) = setup().await;
        let e = employer(&store, &owner).await;
        let c = worker(&store, &owner, e, WorkerType::Contractor).await;
        let a = approved_log(&store, &owner, c).await;
        let b = approved_log(&store, &owner, c).await;
        let mut input = payment(c, e, 25000, Method::Check);
        input.work_log_ids = vec![a, b, a];
        input.event_ids = vec![nid()];
        input.reference = Some("  #1042  ".into());
        input.memo = Some("   ".into());
        let p = record_contractor_payment(&store, &owner, input)
            .await
            .unwrap();
        assert_eq!(p.work_log_ids, vec![a, b]);
        assert_eq!(p.reference.as_deref(), Some("#1042"));
        assert_eq!(p.memo, None);
        assert_eq!(p.created_by, owner.user_id);
        for id in [a, b] {
            let log = crate::work_logs::get_work_log(&store, &owner, id)
                .await
                .unwrap();
            assert_eq!(log.status, WorkLogStatus::Paid);
            assert_eq!(log.payment_id, Some(p.id));
        }
        assert_eq!(
            webhook_count(&store, "contractor_payment.recorded").await,
            1
        );
        assert_eq!(
            count(
                &store,
                "SELECT COUNT(*) FROM audit_log WHERE entity_type = 'contractor_payment' AND action = 'create'"
            )
            .await,
            1
        );
    }

    #[tokio::test]
    async fn work_logs_must_be_this_workers_and_approved_all_or_nothing() {
        let (store, owner) = setup().await;
        let e = employer(&store, &owner).await;
        let c = worker(&store, &owner, e, WorkerType::Contractor).await;
        let other = worker(&store, &owner, e, WorkerType::Contractor).await;
        let good = approved_log(&store, &owner, c).await;
        let submitted = submit_work_log(
            &store,
            &owner,
            NewWorkLog {
                worker_id: c,
                work_date: paid_on(),
                role_id: None,
                shift_id: None,
                event_id: None,
                description: "Pending".into(),
                quantity: None,
                minutes: Some(Minutes(60)),
                amount: None,
            },
        )
        .await
        .unwrap()
        .id;
        let foreign = approved_log(&store, &owner, other).await;

        for bad in [submitted, foreign, nid()] {
            let mut input = payment(c, e, 5000, Method::Ach);
            input.work_log_ids = vec![good, bad];
            let r = record_contractor_payment(&store, &owner, input).await;
            assert_eq!(fields(r), vec!["work_log_ids"]);
        }
        // Nothing was recorded and the approved log is still approved.
        assert_eq!(
            count(&store, "SELECT COUNT(*) FROM contractor_payments").await,
            0
        );
        let still = crate::work_logs::get_work_log(&store, &owner, good)
            .await
            .unwrap();
        assert_eq!(still.status, WorkLogStatus::Approved);
        assert_eq!(still.payment_id, None);
    }

    #[tokio::test]
    async fn permissions_for_record_read_and_void() {
        let (store, owner) = setup().await;
        let e = employer(&store, &owner).await;
        let c1 = worker(&store, &owner, e, WorkerType::Contractor).await;
        let c2 = worker(&store, &owner, e, WorkerType::Contractor).await;
        let accountant = actor_with(&store, &owner, &[AccessRole::Accountant]).await;
        let contractor = worker_actor(&store, &owner, c1, &[AccessRole::Contractor]).await;

        let r =
            record_contractor_payment(&store, &accountant, payment(c1, e, 5000, Method::Ach)).await;
        assert!(matches!(r, Err(Error::Forbidden(_))));
        let r =
            record_contractor_payment(&store, &contractor, payment(c1, e, 5000, Method::Ach)).await;
        assert!(matches!(r, Err(Error::Forbidden(_))));

        let mine = record_contractor_payment(&store, &owner, payment(c1, e, 5000, Method::Ach))
            .await
            .unwrap();
        let theirs = record_contractor_payment(&store, &owner, payment(c2, e, 7000, Method::Ach))
            .await
            .unwrap();

        // Accountant has PayRead: reads anything, but cannot void.
        assert_eq!(
            get_contractor_payment(&store, &accountant, theirs.id)
                .await
                .unwrap()
                .id,
            theirs.id
        );
        let r = void_contractor_payment(
            &store,
            &accountant,
            mine.id,
            VoidContractorPayment {
                reason: Some("x".into()),
            },
        )
        .await;
        assert!(matches!(r, Err(Error::Forbidden(_))));

        // The contractor sees only their own payment, and cannot list another worker's.
        assert_eq!(
            get_contractor_payment(&store, &contractor, mine.id)
                .await
                .unwrap()
                .id,
            mine.id
        );
        assert!(matches!(
            get_contractor_payment(&store, &contractor, theirs.id).await,
            Err(Error::Forbidden(_))
        ));
        let r = list_contractor_payments(
            &store,
            &contractor,
            &ContractorPaymentFilter {
                worker_id: Some(c2),
                ..Default::default()
            },
        )
        .await;
        assert!(matches!(r, Err(Error::Forbidden(_))));
        let mine_list =
            list_my_contractor_payments(&store, &contractor, &ContractorPaymentFilter::default())
                .await
                .unwrap();
        assert_eq!(mine_list.len(), 1);
        assert_eq!(mine_list[0].id, mine.id);
        let all =
            list_contractor_payments(&store, &accountant, &ContractorPaymentFilter::default())
                .await
                .unwrap();
        assert_eq!(all.len(), 2);
    }

    #[tokio::test]
    async fn void_needs_reason_once_and_keeps_logs_paid() {
        let (store, owner) = setup().await;
        let e = employer(&store, &owner).await;
        let c = worker(&store, &owner, e, WorkerType::Contractor).await;
        let log = approved_log(&store, &owner, c).await;
        let mut input = payment(c, e, 5000, Method::Ach);
        input.work_log_ids = vec![log];
        let p = record_contractor_payment(&store, &owner, input)
            .await
            .unwrap();

        let r =
            void_contractor_payment(&store, &owner, p.id, VoidContractorPayment::default()).await;
        assert_eq!(fields(r), vec!["reason"]);

        let v = void_contractor_payment(
            &store,
            &owner,
            p.id,
            VoidContractorPayment {
                reason: Some(" Entered twice ".into()),
            },
        )
        .await
        .unwrap();
        assert!(v.voided);
        assert_eq!(v.void_reason.as_deref(), Some("Entered twice"));
        assert_eq!(
            count(&store, "SELECT COUNT(*) FROM audit_log WHERE entity_type = 'contractor_payment' AND action = 'void'")
                .await,
            1
        );

        let again = void_contractor_payment(
            &store,
            &owner,
            p.id,
            VoidContractorPayment {
                reason: Some("again".into()),
            },
        )
        .await;
        assert!(matches!(again, Err(Error::Conflict(_))));

        let log = crate::work_logs::get_work_log(&store, &owner, log)
            .await
            .unwrap();
        assert_eq!(log.status, WorkLogStatus::Paid);
        assert_eq!(log.payment_id, Some(p.id));
    }

    #[tokio::test]
    async fn totals_exclude_voided_non_reportable_other_years_and_other_employers() {
        let (store, owner) = setup().await;
        let e = employer(&store, &owner).await;
        let other_e = crate::organization::create_legal_employer(
            &store,
            &owner,
            NewLegalEmployer {
                name: "Other LLC".into(),
                ein: None,
                address: addr(),
            },
        )
        .await
        .unwrap()
        .id;
        let c = worker(&store, &owner, e, WorkerType::Contractor).await;
        let d = worker(&store, &owner, e, WorkerType::Contractor).await;

        record_contractor_payment(&store, &owner, payment(c, e, 10000, Method::Ach))
            .await
            .unwrap();
        record_contractor_payment(&store, &owner, payment(c, e, 5000, Method::Card))
            .await
            .unwrap();
        let mut reimb = payment(c, e, 2000, Method::Check);
        reimb.reportable_1099 = Some(false);
        record_contractor_payment(&store, &owner, reimb)
            .await
            .unwrap();
        let voided = record_contractor_payment(&store, &owner, payment(c, e, 3000, Method::Ach))
            .await
            .unwrap();
        void_contractor_payment(
            &store,
            &owner,
            voided.id,
            VoidContractorPayment {
                reason: Some("dup".into()),
            },
        )
        .await
        .unwrap();
        let mut last_year = payment(c, e, 99999, Method::Ach);
        last_year.paid_on = NaiveDate::from_ymd_opt(2025, 12, 31).unwrap();
        record_contractor_payment(&store, &owner, last_year)
            .await
            .unwrap();
        record_contractor_payment(&store, &owner, payment(c, other_e, 40000, Method::Ach))
            .await
            .unwrap();
        record_contractor_payment(&store, &owner, payment(d, e, 800, Method::Ach))
            .await
            .unwrap();

        let totals = totals_by_worker(&store, owner.organization_id, e, 2026)
            .await
            .unwrap();
        let mut expected = vec![(c, Cents(10000), Cents(17000)), (d, Cents(800), Cents(800))];
        expected.sort_by_key(|t| t.0);
        assert_eq!(totals, expected);

        assert!(
            totals_by_worker(&store, owner.organization_id, e, 2030)
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn other_organizations_cannot_see_payments() {
        let (store, owner) = setup().await;
        let e = employer(&store, &owner).await;
        let c = worker(&store, &owner, e, WorkerType::Contractor).await;
        let p = record_contractor_payment(&store, &owner, payment(c, e, 5000, Method::Ach))
            .await
            .unwrap();
        let b = bootstrap(&store).await;
        let outsider = authenticate(&store, &b.token).await.unwrap();
        assert!(matches!(
            get_contractor_payment(&store, &outsider, p.id).await,
            Err(Error::NotFound(_))
        ));
        assert!(
            list_contractor_payments(&store, &outsider, &ContractorPaymentFilter::default())
                .await
                .unwrap()
                .is_empty()
        );
        assert!(
            totals_by_worker(&store, outsider.organization_id, e, 2026)
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn list_filters_by_worker_and_dates() {
        let (store, owner) = setup().await;
        let e = employer(&store, &owner).await;
        let c = worker(&store, &owner, e, WorkerType::Contractor).await;
        let early = record_contractor_payment(&store, &owner, payment(c, e, 100, Method::Ach))
            .await
            .unwrap();
        let mut late_input = payment(c, e, 200, Method::Ach);
        late_input.paid_on = NaiveDate::from_ymd_opt(2026, 11, 1).unwrap();
        let late = record_contractor_payment(&store, &owner, late_input)
            .await
            .unwrap();
        let from = NaiveDate::from_ymd_opt(2026, 11, 10).unwrap();
        let list = list_contractor_payments(
            &store,
            &owner,
            &ContractorPaymentFilter {
                worker_id: Some(c),
                from: Some(from),
                to: None,
            },
        )
        .await
        .unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, early.id);
        let all = list_contractor_payments(
            &store,
            &owner,
            &ContractorPaymentFilter {
                worker_id: Some(c),
                from: None,
                to: Some(late.paid_on),
            },
        )
        .await
        .unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].id, late.id);
    }
}
