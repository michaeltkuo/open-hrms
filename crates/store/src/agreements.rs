//! Compensation agreement services (WP-205). Follows the shape of `organization.rs`:
//! permission check → validate → transaction → audit → commit.
//! Versions are append-only: an amendment is a new version, never an edit.
use chrono::{DateTime, NaiveDate, Utc};
use hrms_core::agreements::*;
use hrms_core::auth::{Actor, Permission};
use hrms_core::ids::new_id;
use hrms_core::workers::{FlsaStatus, WorkerType};
use hrms_core::{Error, FieldError, Result};
use sqlx::sqlite::SqliteConnection;
use uuid::Uuid;

use crate::Store;
use crate::audit;
use crate::db::{Tx, db_err, now};

const ENTITY: &str = "compensation_agreement";
const WORKER: &str = "worker";

#[derive(sqlx::FromRow)]
struct AgreementRow {
    id: Uuid,
    organization_id: Uuid,
    worker_id: Uuid,
    version: i32,
    effective_date: NaiveDate,
    notes: Option<String>,
    source_offer_id: Option<Uuid>,
    created_by: Uuid,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

const AGREEMENT_COLS: &str = "id, organization_id, worker_id, version, effective_date, notes, source_offer_id, created_by, created_at, updated_at";

#[derive(sqlx::FromRow)]
struct PayLineRow {
    id: Uuid,
    position: i32,
    role_id: Option<Uuid>,
    basis: String,
    amount_cents: i64,
    unit_label: Option<String>,
    commission_bps: Option<i32>,
    commission_base: Option<String>,
    draw_cents: Option<i64>,
    overtime_eligible: bool,
    description: Option<String>,
}

const LINE_COLS: &str = "id, position, role_id, basis, amount_cents, unit_label, commission_bps, commission_base, draw_cents, overtime_eligible, description";

/// A stored enum value the code does not know. Only possible if the database was edited by hand.
fn bad_value(field: &str, value: &str) -> Error {
    Error::internal(format!("unknown {field} in database: {value}"))
}

impl PayLineRow {
    fn into_line(self) -> Result<PayLine> {
        Ok(PayLine {
            id: self.id,
            role_id: self.role_id,
            basis: PayBasis::parse(&self.basis).ok_or_else(|| bad_value("basis", &self.basis))?,
            amount: hrms_core::money::Cents(self.amount_cents),
            unit_label: self.unit_label,
            commission_bps: self.commission_bps,
            commission_base: match self.commission_base {
                Some(s) => Some(
                    CommissionBase::parse(&s).ok_or_else(|| bad_value("commission_base", &s))?,
                ),
                None => None,
            },
            draw: self.draw_cents.map(hrms_core::money::Cents),
            overtime_eligible: self.overtime_eligible,
            description: self.description,
            position: self.position,
        })
    }
}

/// Loads an agreement row and its pay lines (in position order).
async fn hydrate(conn: &mut SqliteConnection, r: AgreementRow) -> Result<Agreement> {
    let rows = sqlx::query_as::<_, PayLineRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {LINE_COLS} FROM pay_lines WHERE organization_id = ? AND agreement_id = ? ORDER BY position"
    )))
    .bind(r.organization_id)
    .bind(r.id)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;
    let lines = rows
        .into_iter()
        .map(PayLineRow::into_line)
        .collect::<Result<Vec<_>>>()?;
    Ok(Agreement {
        id: r.id,
        organization_id: r.organization_id,
        worker_id: r.worker_id,
        version: r.version,
        effective_date: r.effective_date,
        notes: r.notes,
        source_offer_id: r.source_offer_id,
        lines,
        created_by: r.created_by,
        created_at: r.created_at,
        updated_at: r.updated_at,
    })
}

/// The worker facts that decide warnings: type, FLSA status and the home location's state.
struct WorkerContext {
    worker_type: WorkerType,
    flsa: Option<FlsaStatus>,
    state: String,
}

/// Reads the worker's warning context, or `NotFound("worker")` when the worker is not in this organization.
/// A worker with no home location is treated as Florida (the organization's default state).
async fn worker_context(
    conn: &mut SqliteConnection,
    org: Uuid,
    worker_id: Uuid,
) -> Result<WorkerContext> {
    let row = sqlx::query_as::<_, (String, Option<String>, Option<String>)>(
        "SELECT w.worker_type, w.flsa_status, l.address_state
         FROM workers w
         LEFT JOIN work_locations l ON l.id = w.home_location_id AND l.organization_id = w.organization_id
         WHERE w.organization_id = ? AND w.id = ?",
    )
    .bind(org)
    .bind(worker_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)?
    .ok_or(Error::NotFound(WORKER))?;
    let (worker_type, flsa, state) = row;
    Ok(WorkerContext {
        worker_type: WorkerType::parse(&worker_type)
            .ok_or_else(|| bad_value("worker_type", &worker_type))?,
        flsa: match flsa {
            Some(s) => Some(FlsaStatus::parse(&s).ok_or_else(|| bad_value("flsa_status", &s))?),
            None => None,
        },
        state: state.unwrap_or_else(|| "FL".into()),
    })
}

async fn role_exists(conn: &mut SqliteConnection, org: Uuid, role: Uuid) -> Result<bool> {
    let n = sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*) FROM job_roles WHERE organization_id = ? AND id = ?",
    )
    .bind(org)
    .bind(role)
    .fetch_one(&mut *conn)
    .await
    .map_err(db_err)?;
    Ok(n > 0)
}

/// Field errors for every pay line whose role does not exist in the organization.
async fn role_errors(
    conn: &mut SqliteConnection,
    org: Uuid,
    lines: &[PayLineInput],
) -> Result<Vec<FieldError>> {
    let mut errs = Vec::new();
    for (i, l) in lines.iter().enumerate() {
        if let Some(role) = l.role_id
            && !role_exists(&mut *conn, org, role).await?
        {
            errs.push(FieldError::new(
                format!("lines[{i}].role_id"),
                "does not exist",
            ));
        }
    }
    Ok(errs)
}

/// Read rule: the worker themself, or `AgreementsRead`.
fn ensure_can_read(actor: &Actor, worker_id: Uuid) -> Result<()> {
    if actor.is_self(worker_id) {
        return Ok(());
    }
    actor.require(Permission::AgreementsRead)
}

/// Writes one new version inside `tx`: checks roles, computes warnings, inserts, audits.
async fn insert_agreement(
    tx: &mut Tx,
    actor: &Actor,
    worker_id: Uuid,
    input: NewAgreement,
    source_offer_id: Option<Uuid>,
) -> Result<(Agreement, Vec<Warning>)> {
    let org = actor.organization_id;
    let ctx = worker_context(tx, org, worker_id).await?;
    let errs = role_errors(tx, org, &input.lines).await?;
    if !errs.is_empty() {
        return Err(Error::Validation(errs));
    }
    let warnings = warnings(
        ctx.worker_type,
        ctx.flsa,
        &input.lines,
        &ctx.state,
        input.effective_date,
    );

    let version = sqlx::query_scalar::<_, i64>(
        "SELECT COALESCE(MAX(version), 0) + 1 FROM compensation_agreements WHERE organization_id = ? AND worker_id = ?",
    )
    .bind(org)
    .bind(worker_id)
    .fetch_one(&mut **tx)
    .await
    .map_err(db_err)? as i32;

    let t = now();
    let mut agreement = Agreement {
        id: new_id(),
        organization_id: org,
        worker_id,
        version,
        effective_date: input.effective_date,
        notes: input
            .notes
            .map(|n| n.trim().to_string())
            .filter(|n| !n.is_empty()),
        source_offer_id,
        lines: Vec::new(),
        created_by: actor.user_id,
        created_at: t,
        updated_at: t,
    };

    sqlx::query(sqlx::AssertSqlSafe(format!(
        "INSERT INTO compensation_agreements ({AGREEMENT_COLS}) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"
    )))
    .bind(agreement.id)
    .bind(agreement.organization_id)
    .bind(agreement.worker_id)
    .bind(agreement.version)
    .bind(agreement.effective_date)
    .bind(&agreement.notes)
    .bind(agreement.source_offer_id)
    .bind(agreement.created_by)
    .bind(agreement.created_at)
    .bind(agreement.updated_at)
    .execute(&mut **tx)
    .await
    .map_err(db_err)?;

    for (position, l) in input.lines.into_iter().enumerate() {
        let line = PayLine {
            id: new_id(),
            role_id: l.role_id,
            basis: l.basis,
            amount: l.amount,
            unit_label: l.unit_label.map(|s| s.trim().to_string()),
            commission_bps: l.commission_bps,
            commission_base: l.commission_base,
            draw: l.draw,
            overtime_eligible: l.overtime_eligible,
            description: l.description.map(|s| s.trim().to_string()),
            position: position as i32,
        };
        sqlx::query(
            "INSERT INTO pay_lines (id, organization_id, agreement_id, position, role_id, basis, amount_cents, unit_label, commission_bps, commission_base, draw_cents, overtime_eligible, description)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(line.id)
        .bind(org)
        .bind(agreement.id)
        .bind(line.position)
        .bind(line.role_id)
        .bind(line.basis.as_str())
        .bind(line.amount.0)
        .bind(&line.unit_label)
        .bind(line.commission_bps)
        .bind(line.commission_base.map(|c| c.as_str()))
        .bind(line.draw.map(|c| c.0))
        .bind(line.overtime_eligible)
        .bind(&line.description)
        .execute(&mut **tx)
        .await
        .map_err(db_err)?;
        agreement.lines.push(line);
    }

    audit::record(
        tx,
        actor,
        "create",
        ENTITY,
        agreement.id,
        None::<&()>,
        Some(&agreement),
    )
    .await?;
    Ok((agreement, warnings))
}

/// Creates the next version for a worker. Returns the agreement and its warnings.
pub async fn create_agreement(
    store: &Store,
    actor: &Actor,
    worker_id: Uuid,
    input: NewAgreement,
) -> Result<(Agreement, Vec<Warning>)> {
    actor.require(Permission::AgreementsWrite)?;
    validate_new_agreement(&input)?;
    let mut tx = store.begin().await?;
    let out = insert_agreement(&mut tx, actor, worker_id, input, None).await?;
    tx.commit().await.map_err(db_err)?;
    Ok(out)
}

/// For offers (WP-210): the same as `create_agreement`, inside the caller's transaction, linked to the offer.
pub async fn create_agreement_in_tx(
    tx: &mut Tx,
    actor: &Actor,
    worker_id: Uuid,
    input: NewAgreement,
    source_offer_id: Option<Uuid>,
) -> Result<Agreement> {
    actor.require(Permission::AgreementsWrite)?;
    validate_new_agreement(&input)?;
    let (agreement, _) = insert_agreement(tx, actor, worker_id, input, source_offer_id).await?;
    Ok(agreement)
}

/// All versions for a worker, newest version first.
pub async fn list_agreements(
    store: &Store,
    actor: &Actor,
    worker_id: Uuid,
) -> Result<Vec<Agreement>> {
    ensure_can_read(actor, worker_id)?;
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    worker_context(&mut conn, actor.organization_id, worker_id).await?;
    let rows = sqlx::query_as::<_, AgreementRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {AGREEMENT_COLS} FROM compensation_agreements WHERE organization_id = ? AND worker_id = ? ORDER BY version DESC"
    )))
    .bind(actor.organization_id)
    .bind(worker_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        out.push(hydrate(&mut conn, r).await?);
    }
    Ok(out)
}

/// One agreement version by id.
pub async fn get_agreement(store: &Store, actor: &Actor, id: Uuid) -> Result<Agreement> {
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    let row = sqlx::query_as::<_, AgreementRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {AGREEMENT_COLS} FROM compensation_agreements WHERE organization_id = ? AND id = ?"
    )))
    .bind(actor.organization_id)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)?
    .ok_or(Error::NotFound(ENTITY))?;
    ensure_can_read(actor, row.worker_id)?;
    hydrate(&mut conn, row).await
}

/// The version in force on `on`: the highest `effective_date <= on`, ties broken by the highest version.
/// `Ok(None)` when no version applies yet.
pub async fn current_agreement(
    store: &Store,
    actor: &Actor,
    worker_id: Uuid,
    on: NaiveDate,
) -> Result<Option<Agreement>> {
    ensure_can_read(actor, worker_id)?;
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    let row = sqlx::query_as::<_, AgreementRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {AGREEMENT_COLS} FROM compensation_agreements
         WHERE organization_id = ? AND worker_id = ? AND effective_date <= ?
         ORDER BY effective_date DESC, version DESC LIMIT 1"
    )))
    .bind(actor.organization_id)
    .bind(worker_id)
    .bind(on)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)?;
    match row {
        Some(r) => Ok(Some(hydrate(&mut conn, r).await?)),
        None => Ok(None),
    }
}

/// Offer-form check (`POST /agreements/check`): field errors (including unknown roles) and warnings.
/// Saves nothing.
pub async fn check_agreement(
    store: &Store,
    actor: &Actor,
    input: AgreementCheckInput,
) -> Result<AgreementCheck> {
    actor.require(Permission::AgreementsRead)?;
    let mut check = hrms_core::agreements::check_pay_lines(&input);
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    check
        .errors
        .extend(role_errors(&mut conn, actor.organization_id, &input.lines).await?);
    Ok(check)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::organization::{create_legal_employer, create_work_location};
    use crate::roles::create_job_role;
    use crate::testing::{actor_with, setup};
    use crate::users::{NewUser, authenticate, create_token, create_user};
    use crate::workers::create_worker;
    use hrms_core::auth::{AccessRole, ActorType};
    use hrms_core::money::Cents;
    use hrms_core::organization::{Address, NewLegalEmployer, NewWorkLocation};
    use hrms_core::roles::{Eeo1Category, NewJobRole, PayBasis as RolePayBasis, WorkerEligibility};
    use hrms_core::workers::{FlsaStatus, NewWorker, WorkerStatus, WorkerType};

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    fn hourly(amount: i64) -> PayLineInput {
        PayLineInput {
            role_id: None,
            basis: PayBasis::Hourly,
            amount: Cents(amount),
            unit_label: None,
            commission_bps: None,
            commission_base: None,
            draw: None,
            overtime_eligible: false,
            description: None,
        }
    }

    fn agreement(on: NaiveDate, lines: Vec<PayLineInput>) -> NewAgreement {
        NewAgreement {
            effective_date: on,
            lines,
            notes: None,
        }
    }

    /// Owner's org with an employer, a Florida location, and one employee at that location.
    async fn fixture(store: &Store, owner: &Actor) -> (Uuid, Uuid) {
        let employer = create_legal_employer(
            store,
            owner,
            NewLegalEmployer {
                name: format!("Studio LLC {}", uuid::Uuid::now_v7()),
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
        let location = create_work_location(
            store,
            owner,
            NewWorkLocation {
                legal_employer_id: employer.id,
                name: "HQ".into(),
                address: Address {
                    line1: "1 Main St".into(),
                    line2: None,
                    city: "Orlando".into(),
                    state: "FL".into(),
                    postal_code: "32801".into(),
                },
                time_zone: "America/New_York".into(),
            },
        )
        .await
        .unwrap();
        let worker = create_worker(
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
        .unwrap();
        (worker.id, employer.id)
    }

    /// A user linked to `worker_id` with the given access roles.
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
    async fn amendments_are_new_versions_and_current_follows_effective_date() {
        let (store, owner) = setup().await;
        let (worker, _) = fixture(&store, &owner).await;

        let (v1, w1) = create_agreement(
            &store,
            &owner,
            worker,
            agreement(d(2026, 1, 1), vec![hourly(2000)]),
        )
        .await
        .unwrap();
        assert_eq!(v1.version, 1);
        assert!(w1.is_empty());
        assert_eq!(v1.lines.len(), 1);
        assert_eq!(v1.lines[0].position, 0);

        let (v2, _) = create_agreement(
            &store,
            &owner,
            worker,
            agreement(d(2026, 6, 1), vec![hourly(2500)]),
        )
        .await
        .unwrap();
        assert_eq!(v2.version, 2);

        // v1 is never edited: reading it back gives the same content.
        assert_eq!(get_agreement(&store, &owner, v1.id).await.unwrap(), v1);

        let list = list_agreements(&store, &owner, worker).await.unwrap();
        assert_eq!(list.iter().map(|a| a.version).collect::<Vec<_>>(), [2, 1]);

        assert!(
            current_agreement(&store, &owner, worker, d(2025, 12, 31))
                .await
                .unwrap()
                .is_none()
        );
        assert_eq!(
            current_agreement(&store, &owner, worker, d(2026, 3, 1))
                .await
                .unwrap()
                .unwrap()
                .version,
            1
        );
        assert_eq!(
            current_agreement(&store, &owner, worker, d(2026, 6, 1))
                .await
                .unwrap()
                .unwrap()
                .version,
            2
        );
    }

    #[tokio::test]
    async fn warnings_are_returned_and_never_block() {
        let (store, owner) = setup().await;
        let (worker, _) = fixture(&store, &owner).await;
        // Florida minimum wage on 2026-01-01 is $14.00; $7.00 saves with a warning.
        let (_, warnings) = create_agreement(
            &store,
            &owner,
            worker,
            agreement(d(2026, 1, 1), vec![hourly(700)]),
        )
        .await
        .unwrap();
        assert_eq!(
            warnings,
            vec![Warning::BelowMinimumWage {
                line: 0,
                minimum: Cents(1400)
            }]
        );
    }

    #[tokio::test]
    async fn read_rules_self_permission_and_org_isolation() {
        let (store, owner) = setup().await;
        let (worker, _) = fixture(&store, &owner).await;
        let (a, _) = create_agreement(
            &store,
            &owner,
            worker,
            agreement(d(2026, 1, 1), vec![hourly(2000)]),
        )
        .await
        .unwrap();

        let me = worker_actor(&store, &owner, worker).await;
        assert_eq!(list_agreements(&store, &me, worker).await.unwrap().len(), 1);
        assert!(get_agreement(&store, &me, a.id).await.is_ok());

        // Another employee, no agreement permission: forbidden.
        let other_worker = {
            let (w, _) = fixture(&store, &owner).await;
            w
        };
        let other = worker_actor(&store, &owner, other_worker).await;
        assert!(matches!(
            list_agreements(&store, &other, worker).await,
            Err(Error::Forbidden(_))
        ));
        assert!(matches!(
            get_agreement(&store, &other, a.id).await,
            Err(Error::Forbidden(_))
        ));

        // Accountants read but cannot write.
        let accountant = actor_with(&store, &owner, &[AccessRole::Accountant]).await;
        assert!(list_agreements(&store, &accountant, worker).await.is_ok());
        assert!(matches!(
            create_agreement(
                &store,
                &accountant,
                worker,
                agreement(d(2026, 7, 1), vec![hourly(2000)])
            )
            .await,
            Err(Error::Forbidden(_))
        ));

        // Another organization sees nothing.
        let stranger = Actor {
            organization_id: new_id(),
            ..owner.clone()
        };
        assert!(matches!(
            get_agreement(&store, &stranger, a.id).await,
            Err(Error::NotFound(_))
        ));
        assert!(matches!(
            list_agreements(&store, &stranger, worker).await,
            Err(Error::NotFound(_))
        ));
    }

    #[tokio::test]
    async fn unknown_role_is_a_validation_error() {
        let (store, owner) = setup().await;
        let (worker, _) = fixture(&store, &owner).await;
        let mut line = hourly(2000);
        line.role_id = Some(new_id());
        let err = create_agreement(&store, &owner, worker, agreement(d(2026, 1, 1), vec![line]))
            .await
            .unwrap_err();
        let Error::Validation(fields) = err else {
            panic!("expected validation error")
        };
        assert_eq!(fields[0].field, "lines[0].role_id");
    }

    #[tokio::test]
    async fn role_lines_resolve_and_store_round_trip() {
        let (store, owner) = setup().await;
        let (worker, _) = fixture(&store, &owner).await;
        let role = create_job_role(
            &store,
            &owner,
            NewJobRole {
                name: "Second Shooter".into(),
                description: None,
                default_pay_basis: RolePayBasis::PerEvent,
                default_rate: None,
                eligibility: WorkerEligibility::Both,
                workers_comp_code: None,
                eeo1_category: Some(Eeo1Category::Professionals),
                flsa_exempt_eligible: None,
            },
        )
        .await
        .unwrap();
        let per_event = PayLineInput {
            role_id: Some(role.id),
            basis: PayBasis::PerEvent,
            amount: Cents(15000),
            unit_label: None,
            commission_bps: None,
            commission_base: None,
            draw: None,
            overtime_eligible: true,
            description: Some("  Per wedding  ".into()),
        };
        let (a, _) = create_agreement(
            &store,
            &owner,
            worker,
            agreement(d(2026, 1, 1), vec![per_event.clone(), hourly(2000)]),
        )
        .await
        .unwrap();
        let back = get_agreement(&store, &owner, a.id).await.unwrap();
        assert_eq!(back, a);
        assert_eq!(back.lines[0].description.as_deref(), Some("Per wedding"));
        assert_eq!(
            resolve_pay_line(&back.lines, Some(role.id)).unwrap().basis,
            PayBasis::PerEvent
        );
        assert_eq!(
            resolve_pay_line(&back.lines, None).unwrap().basis,
            PayBasis::Hourly
        );
    }

    #[tokio::test]
    async fn create_in_tx_links_the_source_offer() {
        let (store, owner) = setup().await;
        let (worker, _) = fixture(&store, &owner).await;
        let offer_id = new_id();
        let mut tx = store.begin().await.unwrap();
        let a = create_agreement_in_tx(
            &mut tx,
            &owner,
            worker,
            agreement(d(2026, 1, 1), vec![hourly(2000)]),
            Some(offer_id),
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        assert_eq!(a.source_offer_id, Some(offer_id));
        assert_eq!(get_agreement(&store, &owner, a.id).await.unwrap(), a);
    }

    #[tokio::test]
    async fn check_reports_unknown_roles_without_saving() {
        let (store, owner) = setup().await;
        let mut line = hourly(700);
        line.role_id = Some(new_id());
        let c = check_agreement(
            &store,
            &owner,
            AgreementCheckInput {
                worker_type: WorkerType::Employee,
                flsa_status: Some(FlsaStatus::NonExempt),
                state: "FL".into(),
                date: d(2026, 1, 1),
                lines: vec![line],
            },
        )
        .await
        .unwrap();
        let fields: Vec<&str> = c.errors.iter().map(|e| e.field.as_str()).collect();
        assert_eq!(fields, ["lines[0].role_id"]);
        assert_eq!(c.warnings.len(), 1);
    }
}
