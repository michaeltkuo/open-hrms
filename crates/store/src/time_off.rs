//! Time off services (WP-401): types, accrual policies, holidays, the balance ledger and accrual.
//!
//! Permissions: configuration and adjustments need `TimeOffConfigure`; reads of types, policies
//! and holidays need `OrgRead`; reading a balance or ledger needs the worker themself, or
//! `TimeOffApprove`, or `PayRead`.
//!
//! The `*_in_tx` functions and the batch jobs are called by other work packages inside their own
//! transactions (time-off requests WP-402, pay-run lock WP-404, the daily loop). The caller has
//! already checked its permission, so those functions only check the organization and the data.
use std::collections::HashMap;

use chrono::{DateTime, Datelike, NaiveDate, Utc};
use hrms_core::auth::{Actor, Permission};
use hrms_core::ids::new_id;
use hrms_core::time::Minutes;
use hrms_core::time_off::*;
use hrms_core::workers::WorkerType;
use hrms_core::{Error, FieldError, Result};
use uuid::Uuid;

use crate::Store;
use crate::audit;
use crate::db::{Tx, db_err, now};
use crate::organization;
use crate::webhooks;

const TYPE: &str = "time_off_type";
const POLICY: &str = "time_off_policy";
const HOLIDAY: &str = "holiday";
const LEDGER: &str = "time_off_ledger";

fn field(name: &str, message: &str) -> Error {
    Error::Validation(vec![FieldError::new(name, message)])
}

// ---------- row mapping ----------

#[derive(sqlx::FromRow)]
struct TypeRow {
    id: Uuid,
    organization_id: Uuid,
    name: String,
    code: String,
    paid: bool,
    tracks_balance: bool,
    active: bool,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl From<TypeRow> for TimeOffType {
    fn from(r: TypeRow) -> Self {
        TimeOffType {
            id: r.id,
            organization_id: r.organization_id,
            name: r.name,
            code: r.code,
            paid: r.paid,
            tracks_balance: r.tracks_balance,
            active: r.active,
            created_at: r.created_at,
            updated_at: r.updated_at,
        }
    }
}

const TYPE_COLS: &str =
    "id, organization_id, name, code, paid, tracks_balance, active, created_at, updated_at";

#[derive(sqlx::FromRow)]
struct PolicyRow {
    id: Uuid,
    organization_id: Uuid,
    type_id: Uuid,
    name: String,
    worker_types: String,
    location_ids: String,
    accrual_method: String,
    accrual_minutes: Option<i64>,
    accrual_grant_month: Option<i64>,
    accrual_grant_day: Option<i64>,
    cap_minutes: Option<i64>,
    carryover_minutes: Option<i64>,
    waiting_days: i32,
    active: bool,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

const POLICY_COLS: &str = "id, organization_id, type_id, name, worker_types, location_ids, accrual_method, accrual_minutes, accrual_grant_month, accrual_grant_day, cap_minutes, carryover_minutes, waiting_days, active, created_at, updated_at";

fn corrupt(what: &str) -> Error {
    Error::Internal(format!("corrupt {what} in database"))
}

/// Accrual method to the four columns: (method, minutes, grant month, grant day).
fn accrual_columns(a: &AccrualMethod) -> (&'static str, Option<i64>, Option<i64>, Option<i64>) {
    match *a {
        AccrualMethod::PerHourWorked {
            minutes_per_hour_worked,
        } => ("per_hour_worked", Some(minutes_per_hour_worked), None, None),
        AccrualMethod::PerPayPeriod { minutes } => ("per_pay_period", Some(minutes), None, None),
        AccrualMethod::AnnualGrant {
            minutes,
            grant_month,
            grant_day,
        } => (
            "annual_grant",
            Some(minutes),
            Some(grant_month.into()),
            Some(grant_day.into()),
        ),
        AccrualMethod::None => ("none", None, None, None),
    }
}

fn accrual_from_row(r: &PolicyRow) -> Result<AccrualMethod> {
    let minutes = r.accrual_minutes.unwrap_or(0);
    Ok(match r.accrual_method.as_str() {
        "per_hour_worked" => AccrualMethod::PerHourWorked {
            minutes_per_hour_worked: minutes,
        },
        "per_pay_period" => AccrualMethod::PerPayPeriod { minutes },
        "annual_grant" => AccrualMethod::AnnualGrant {
            minutes,
            grant_month: r
                .accrual_grant_month
                .and_then(|m| u32::try_from(m).ok())
                .ok_or_else(|| corrupt("accrual grant month"))?,
            grant_day: r
                .accrual_grant_day
                .and_then(|d| u32::try_from(d).ok())
                .ok_or_else(|| corrupt("accrual grant day"))?,
        },
        "none" => AccrualMethod::None,
        _ => return Err(corrupt("accrual method")),
    })
}

fn policy_from_row(r: PolicyRow) -> Result<TimeOffPolicy> {
    let worker_types: Vec<WorkerType> =
        serde_json::from_str(&r.worker_types).map_err(|_| corrupt("worker types"))?;
    let location_ids: Vec<Uuid> =
        serde_json::from_str(&r.location_ids).map_err(|_| corrupt("location ids"))?;
    Ok(TimeOffPolicy {
        accrual: accrual_from_row(&r)?,
        id: r.id,
        organization_id: r.organization_id,
        type_id: r.type_id,
        name: r.name,
        worker_types,
        location_ids,
        cap_minutes: r.cap_minutes,
        carryover_minutes: r.carryover_minutes,
        waiting_days: r.waiting_days,
        active: r.active,
        created_at: r.created_at,
        updated_at: r.updated_at,
    })
}

#[derive(sqlx::FromRow)]
struct HolidayRow {
    id: Uuid,
    organization_id: Uuid,
    legal_employer_id: Option<Uuid>,
    date: NaiveDate,
    name: String,
    paid: bool,
}

impl From<HolidayRow> for Holiday {
    fn from(r: HolidayRow) -> Self {
        Holiday {
            id: r.id,
            organization_id: r.organization_id,
            legal_employer_id: r.legal_employer_id,
            date: r.date,
            name: r.name,
            paid: r.paid,
        }
    }
}

const HOLIDAY_COLS: &str = "id, organization_id, legal_employer_id, date, name, paid";

#[derive(sqlx::FromRow)]
struct LedgerRow {
    id: Uuid,
    organization_id: Uuid,
    worker_id: Uuid,
    type_id: Uuid,
    date: NaiveDate,
    minutes: i64,
    kind: String,
    reference: Option<String>,
    note: Option<String>,
    created_by: Uuid,
    created_at: DateTime<Utc>,
}

const LEDGER_COLS: &str = "id, organization_id, worker_id, type_id, date, minutes, kind, reference, note, created_by, created_at";

fn ledger_from_row(r: LedgerRow) -> Result<LedgerEntry> {
    Ok(LedgerEntry {
        kind: LedgerKind::parse(&r.kind).ok_or_else(|| corrupt("ledger kind"))?,
        id: r.id,
        organization_id: r.organization_id,
        worker_id: r.worker_id,
        type_id: r.type_id,
        date: r.date,
        minutes: r.minutes,
        reference: r.reference,
        note: r.note,
        created_by: r.created_by,
        created_at: r.created_at,
    })
}

/// The worker fields that decide which policies apply and when accrual starts.
struct Eligibility {
    worker_type: WorkerType,
    home_location_id: Option<Uuid>,
    start_date: Option<NaiveDate>,
}

#[derive(sqlx::FromRow)]
struct EligibilityRow {
    id: Uuid,
    worker_type: String,
    home_location_id: Option<Uuid>,
    start_date: Option<NaiveDate>,
}

fn eligibility_from_row(r: &EligibilityRow) -> Result<(Uuid, Eligibility)> {
    Ok((
        r.id,
        Eligibility {
            worker_type: WorkerType::parse(&r.worker_type).ok_or_else(|| corrupt("worker type"))?,
            home_location_id: r.home_location_id,
            start_date: r.start_date,
        },
    ))
}

// ---------- queries (run on a connection or inside a transaction) ----------

async fn load_type(
    conn: &mut sqlx::sqlite::SqliteConnection,
    org: Uuid,
    id: Uuid,
) -> Result<TimeOffType> {
    sqlx::query_as::<_, TypeRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {TYPE_COLS} FROM time_off_types WHERE organization_id = ? AND id = ?"
    )))
    .bind(org)
    .bind(id)
    .fetch_optional(conn)
    .await
    .map_err(db_err)?
    .map(Into::into)
    .ok_or(Error::NotFound(TYPE))
}

async fn load_types(
    conn: &mut sqlx::sqlite::SqliteConnection,
    org: Uuid,
) -> Result<Vec<TimeOffType>> {
    let rows = sqlx::query_as::<_, TypeRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {TYPE_COLS} FROM time_off_types WHERE organization_id = ? ORDER BY name"
    )))
    .bind(org)
    .fetch_all(conn)
    .await
    .map_err(db_err)?;
    Ok(rows.into_iter().map(Into::into).collect())
}

async fn load_policies(
    conn: &mut sqlx::sqlite::SqliteConnection,
    org: Uuid,
) -> Result<Vec<TimeOffPolicy>> {
    let rows = sqlx::query_as::<_, PolicyRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {POLICY_COLS} FROM time_off_policies WHERE organization_id = ? ORDER BY name"
    )))
    .bind(org)
    .fetch_all(conn)
    .await
    .map_err(db_err)?;
    rows.into_iter().map(policy_from_row).collect()
}

async fn load_policy(
    conn: &mut sqlx::sqlite::SqliteConnection,
    org: Uuid,
    id: Uuid,
) -> Result<TimeOffPolicy> {
    let row = sqlx::query_as::<_, PolicyRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {POLICY_COLS} FROM time_off_policies WHERE organization_id = ? AND id = ?"
    )))
    .bind(org)
    .bind(id)
    .fetch_optional(conn)
    .await
    .map_err(db_err)?
    .ok_or(Error::NotFound(POLICY))?;
    policy_from_row(row)
}

/// The worker must exist in the organization. Returns the fields accrual needs.
async fn ensure_worker(
    conn: &mut sqlx::sqlite::SqliteConnection,
    org: Uuid,
    worker_id: Uuid,
) -> Result<Eligibility> {
    let row = sqlx::query_as::<_, EligibilityRow>(
        "SELECT id, worker_type, home_location_id, start_date FROM workers WHERE organization_id = ? AND id = ?",
    )
    .bind(org)
    .bind(worker_id)
    .fetch_optional(conn)
    .await
    .map_err(db_err)?
    .ok_or(Error::NotFound("worker"))?;
    Ok(eligibility_from_row(&row)?.1)
}

async fn load_eligibility(
    conn: &mut sqlx::sqlite::SqliteConnection,
    org: Uuid,
) -> Result<Vec<(Uuid, Eligibility)>> {
    let rows = sqlx::query_as::<_, EligibilityRow>(
        "SELECT id, worker_type, home_location_id, start_date FROM workers WHERE organization_id = ?",
    )
    .bind(org)
    .fetch_all(conn)
    .await
    .map_err(db_err)?;
    rows.iter().map(eligibility_from_row).collect()
}

/// Sum of ledger minutes for one worker and type dated on or before `on`.
async fn balance_in(
    conn: &mut sqlx::sqlite::SqliteConnection,
    org: Uuid,
    worker_id: Uuid,
    type_id: Uuid,
    on: NaiveDate,
) -> Result<i64> {
    let sum: Option<i64> = sqlx::query_scalar(
        "SELECT SUM(minutes) FROM time_off_ledger
         WHERE organization_id = ? AND worker_id = ? AND type_id = ? AND date <= ?",
    )
    .bind(org)
    .bind(worker_id)
    .bind(type_id)
    .bind(on)
    .fetch_one(conn)
    .await
    .map_err(db_err)?;
    Ok(sum.unwrap_or(0))
}

/// Whether a ledger entry with this reference already exists. Makes accrual and grants idempotent.
async fn ledger_has_reference(
    conn: &mut sqlx::sqlite::SqliteConnection,
    org: Uuid,
    worker_id: Uuid,
    type_id: Uuid,
    reference: &str,
) -> Result<bool> {
    let n: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM time_off_ledger
         WHERE organization_id = ? AND worker_id = ? AND type_id = ? AND reference = ?",
    )
    .bind(org)
    .bind(worker_id)
    .bind(type_id)
    .bind(reference)
    .fetch_one(conn)
    .await
    .map_err(db_err)?;
    Ok(n > 0)
}

/// Whether a holiday already exists for the same date and scope (`None` = every employer).
async fn holiday_exists(
    conn: &mut sqlx::sqlite::SqliteConnection,
    org: Uuid,
    legal_employer_id: Option<Uuid>,
    date: NaiveDate,
) -> Result<bool> {
    let n: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM holidays
         WHERE organization_id = ? AND legal_employer_id IS ? AND date = ?",
    )
    .bind(org)
    .bind(legal_employer_id)
    .bind(date)
    .fetch_one(conn)
    .await
    .map_err(db_err)?;
    Ok(n > 0)
}

// ---------- posting (inside a transaction, with audit) ----------

struct Posting {
    worker_id: Uuid,
    type_id: Uuid,
    date: NaiveDate,
    minutes: i64,
    kind: LedgerKind,
    reference: Option<String>,
    note: Option<String>,
}

async fn post(tx: &mut Tx, actor: &Actor, p: Posting) -> Result<LedgerEntry> {
    let e = LedgerEntry {
        id: new_id(),
        organization_id: actor.organization_id,
        worker_id: p.worker_id,
        type_id: p.type_id,
        date: p.date,
        minutes: p.minutes,
        kind: p.kind,
        reference: p.reference,
        note: p.note,
        created_by: actor.user_id,
        created_at: now(),
    };
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "INSERT INTO time_off_ledger ({LEDGER_COLS}) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"
    )))
    .bind(e.id)
    .bind(e.organization_id)
    .bind(e.worker_id)
    .bind(e.type_id)
    .bind(e.date)
    .bind(e.minutes)
    .bind(e.kind.as_str())
    .bind(&e.reference)
    .bind(&e.note)
    .bind(e.created_by)
    .bind(e.created_at)
    .execute(&mut **tx)
    .await
    .map_err(db_err)?;
    audit::record(
        tx,
        actor,
        e.kind.as_str(),
        LEDGER,
        e.id,
        None::<&()>,
        Some(&e),
    )
    .await?;
    Ok(e)
}

// ---------- time-off types ----------

/// Creates a time-off type. Needs `TimeOffConfigure`. Codes are unique per organization.
pub async fn create_time_off_type(
    store: &Store,
    actor: &Actor,
    input: NewTimeOffType,
) -> Result<TimeOffType> {
    actor.require(Permission::TimeOffConfigure)?;
    validate_new_time_off_type(&input)?;
    let t = now();
    let ty = TimeOffType {
        id: new_id(),
        organization_id: actor.organization_id,
        name: input.name.trim().to_string(),
        code: input.code,
        paid: input.paid,
        tracks_balance: input.tracks_balance,
        active: true,
        created_at: t,
        updated_at: t,
    };
    let mut tx = store.begin().await?;
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "INSERT INTO time_off_types ({TYPE_COLS}) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)"
    )))
    .bind(ty.id)
    .bind(ty.organization_id)
    .bind(&ty.name)
    .bind(&ty.code)
    .bind(ty.paid)
    .bind(ty.tracks_balance)
    .bind(ty.active)
    .bind(ty.created_at)
    .bind(ty.updated_at)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    audit::record(
        &mut tx,
        actor,
        "create",
        TYPE,
        ty.id,
        None::<&()>,
        Some(&ty),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(ty)
}

/// Reads one time-off type. Needs `OrgRead`.
pub async fn get_time_off_type(store: &Store, actor: &Actor, id: Uuid) -> Result<TimeOffType> {
    actor.require(Permission::OrgRead)?;
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    load_type(&mut conn, actor.organization_id, id).await
}

/// Lists time-off types by name. Needs `OrgRead`.
pub async fn list_time_off_types(store: &Store, actor: &Actor) -> Result<Vec<TimeOffType>> {
    actor.require(Permission::OrgRead)?;
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    load_types(&mut conn, actor.organization_id).await
}

/// Changes a type's name, paid flag, balance tracking or active flag. The code cannot change.
pub async fn update_time_off_type(
    store: &Store,
    actor: &Actor,
    id: Uuid,
    input: UpdateTimeOffType,
) -> Result<TimeOffType> {
    actor.require(Permission::TimeOffConfigure)?;
    validate_update_time_off_type(&input)?;
    let before = get_time_off_type(store, actor, id).await?;
    let mut after = before.clone();
    if let Some(name) = input.name {
        after.name = name.trim().to_string();
    }
    if let Some(paid) = input.paid {
        after.paid = paid;
    }
    if let Some(tracks) = input.tracks_balance {
        after.tracks_balance = tracks;
    }
    if let Some(active) = input.active {
        after.active = active;
    }
    after.updated_at = now();
    let mut tx = store.begin().await?;
    sqlx::query(
        "UPDATE time_off_types SET name = ?, paid = ?, tracks_balance = ?, active = ?, updated_at = ?
         WHERE organization_id = ? AND id = ?",
    )
    .bind(&after.name)
    .bind(after.paid)
    .bind(after.tracks_balance)
    .bind(after.active)
    .bind(after.updated_at)
    .bind(actor.organization_id)
    .bind(id)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    audit::record(
        &mut tx,
        actor,
        "update",
        TYPE,
        id,
        Some(&before),
        Some(&after),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(after)
}

// ---------- accrual policies ----------

/// A policy that accrues must point at a type that keeps a balance.
fn check_accrual_fits_type(ty: &TimeOffType, accrual: &AccrualMethod) -> Result<()> {
    if !matches!(accrual, AccrualMethod::None) && !ty.tracks_balance {
        return Err(field(
            "type_id",
            "does not track a balance, so a policy cannot accrue to it",
        ));
    }
    Ok(())
}

/// Every location id must exist in this organization.
async fn check_locations(store: &Store, actor: &Actor, ids: &[Uuid]) -> Result<()> {
    for id in ids {
        organization::get_work_location(store, actor, *id)
            .await
            .map_err(|_| {
                field(
                    "location_ids",
                    "contains a work location that does not exist",
                )
            })?;
    }
    Ok(())
}

/// Creates an accrual policy for a type. Needs `TimeOffConfigure`.
pub async fn create_time_off_policy(
    store: &Store,
    actor: &Actor,
    input: NewTimeOffPolicy,
) -> Result<TimeOffPolicy> {
    actor.require(Permission::TimeOffConfigure)?;
    validate_new_time_off_policy(&input)?;
    let ty = get_time_off_type(store, actor, input.type_id)
        .await
        .map_err(|_| field("type_id", "does not exist"))?;
    if !ty.active {
        return Err(field("type_id", "is inactive"));
    }
    check_accrual_fits_type(&ty, &input.accrual)?;
    check_locations(store, actor, &input.location_ids).await?;
    let t = now();
    let p = TimeOffPolicy {
        id: new_id(),
        organization_id: actor.organization_id,
        type_id: input.type_id,
        name: input.name.trim().to_string(),
        worker_types: input.worker_types,
        location_ids: input.location_ids,
        accrual: input.accrual,
        cap_minutes: input.cap_minutes,
        carryover_minutes: input.carryover_minutes,
        waiting_days: input.waiting_days,
        active: true,
        created_at: t,
        updated_at: t,
    };
    let (method, minutes, month, day) = accrual_columns(&p.accrual);
    let mut tx = store.begin().await?;
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "INSERT INTO time_off_policies ({POLICY_COLS}) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"
    )))
    .bind(p.id)
    .bind(p.organization_id)
    .bind(p.type_id)
    .bind(&p.name)
    .bind(serde_json::to_string(&p.worker_types).map_err(Error::internal)?)
    .bind(serde_json::to_string(&p.location_ids).map_err(Error::internal)?)
    .bind(method)
    .bind(minutes)
    .bind(month)
    .bind(day)
    .bind(p.cap_minutes)
    .bind(p.carryover_minutes)
    .bind(p.waiting_days)
    .bind(p.active)
    .bind(p.created_at)
    .bind(p.updated_at)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    audit::record(
        &mut tx,
        actor,
        "create",
        POLICY,
        p.id,
        None::<&()>,
        Some(&p),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(p)
}

/// Reads one policy. Needs `OrgRead`.
pub async fn get_time_off_policy(store: &Store, actor: &Actor, id: Uuid) -> Result<TimeOffPolicy> {
    actor.require(Permission::OrgRead)?;
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    load_policy(&mut conn, actor.organization_id, id).await
}

/// Lists policies by name. Needs `OrgRead`.
pub async fn list_time_off_policies(store: &Store, actor: &Actor) -> Result<Vec<TimeOffPolicy>> {
    actor.require(Permission::OrgRead)?;
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    load_policies(&mut conn, actor.organization_id).await
}

/// Changes a policy. Its type cannot change. Needs `TimeOffConfigure`.
pub async fn update_time_off_policy(
    store: &Store,
    actor: &Actor,
    id: Uuid,
    input: UpdateTimeOffPolicy,
) -> Result<TimeOffPolicy> {
    actor.require(Permission::TimeOffConfigure)?;
    validate_update_time_off_policy(&input)?;
    let before = get_time_off_policy(store, actor, id).await?;
    let mut after = before.clone();
    if let Some(name) = input.name {
        after.name = name.trim().to_string();
    }
    if let Some(types) = input.worker_types {
        after.worker_types = types;
    }
    if let Some(ids) = input.location_ids {
        check_locations(store, actor, &ids).await?;
        after.location_ids = ids;
    }
    if let Some(accrual) = input.accrual {
        after.accrual = accrual;
    }
    if let Some(cap) = input.cap_minutes {
        after.cap_minutes = cap;
    }
    if let Some(carry) = input.carryover_minutes {
        after.carryover_minutes = carry;
    }
    if let Some(days) = input.waiting_days {
        after.waiting_days = days;
    }
    if let Some(active) = input.active {
        after.active = active;
    }
    let ty = get_time_off_type(store, actor, after.type_id).await?;
    check_accrual_fits_type(&ty, &after.accrual)?;
    after.updated_at = now();
    let (method, minutes, month, day) = accrual_columns(&after.accrual);
    let mut tx = store.begin().await?;
    sqlx::query(
        "UPDATE time_off_policies SET name = ?, worker_types = ?, location_ids = ?, accrual_method = ?,
         accrual_minutes = ?, accrual_grant_month = ?, accrual_grant_day = ?, cap_minutes = ?,
         carryover_minutes = ?, waiting_days = ?, active = ?, updated_at = ?
         WHERE organization_id = ? AND id = ?",
    )
    .bind(&after.name)
    .bind(serde_json::to_string(&after.worker_types).map_err(Error::internal)?)
    .bind(serde_json::to_string(&after.location_ids).map_err(Error::internal)?)
    .bind(method)
    .bind(minutes)
    .bind(month)
    .bind(day)
    .bind(after.cap_minutes)
    .bind(after.carryover_minutes)
    .bind(after.waiting_days)
    .bind(after.active)
    .bind(after.updated_at)
    .bind(actor.organization_id)
    .bind(id)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    audit::record(
        &mut tx,
        actor,
        "update",
        POLICY,
        id,
        Some(&before),
        Some(&after),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(after)
}

/// The active policies that apply to a worker, given the worker's type and home location.
/// Pure rule in `hrms_core::time_off::policies_for`; this loads the data it needs. Needs the
/// worker themself, `TimeOffApprove` or `PayRead`.
pub async fn applicable_policies(
    store: &Store,
    actor: &Actor,
    worker_id: Uuid,
) -> Result<Vec<TimeOffPolicy>> {
    require_balance_read(actor, worker_id)?;
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    let w = ensure_worker(&mut conn, actor.organization_id, worker_id).await?;
    let all = load_policies(&mut conn, actor.organization_id).await?;
    Ok(
        hrms_core::time_off::policies_for(&all, w.worker_type, w.home_location_id)
            .into_iter()
            .cloned()
            .collect(),
    )
}

// ---------- holidays ----------

/// Creates one holiday. `legal_employer_id` of `None` applies to every employer.
/// Needs `TimeOffConfigure`. A second holiday on the same date and scope is a conflict.
pub async fn create_holiday(store: &Store, actor: &Actor, input: NewHoliday) -> Result<Holiday> {
    actor.require(Permission::TimeOffConfigure)?;
    validate_new_holiday(&input)?;
    check_employer(store, actor, input.legal_employer_id).await?;
    let h = Holiday {
        id: new_id(),
        organization_id: actor.organization_id,
        legal_employer_id: input.legal_employer_id,
        date: input.date,
        name: input.name.trim().to_string(),
        paid: input.paid,
    };
    let mut tx = store.begin().await?;
    if holiday_exists(&mut tx, h.organization_id, h.legal_employer_id, h.date).await? {
        return Err(Error::Conflict(format!(
            "a holiday already exists on {}",
            h.date
        )));
    }
    insert_holiday(&mut tx, actor, &h).await?;
    tx.commit().await.map_err(db_err)?;
    Ok(h)
}

/// The legal employer, if given, must exist and be active.
async fn check_employer(store: &Store, actor: &Actor, id: Option<Uuid>) -> Result<()> {
    let Some(id) = id else { return Ok(()) };
    let employer = organization::get_legal_employer(store, actor, id)
        .await
        .map_err(|_| field("legal_employer_id", "does not exist"))?;
    if !employer.active {
        return Err(field("legal_employer_id", "is inactive"));
    }
    Ok(())
}

async fn insert_holiday(tx: &mut Tx, actor: &Actor, h: &Holiday) -> Result<()> {
    sqlx::query(
        "INSERT INTO holidays (id, organization_id, legal_employer_id, date, name, paid) VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(h.id)
    .bind(h.organization_id)
    .bind(h.legal_employer_id)
    .bind(h.date)
    .bind(&h.name)
    .bind(h.paid)
    .execute(&mut **tx)
    .await
    .map_err(db_err)?;
    audit::record(tx, actor, "create", HOLIDAY, h.id, None::<&()>, Some(h)).await
}

/// Lists holidays by date. `year` and `legal_employer_id` filter; a holiday for every employer
/// also matches an employer filter. Needs `OrgRead`.
pub async fn list_holidays(
    store: &Store,
    actor: &Actor,
    year: Option<i32>,
    legal_employer_id: Option<Uuid>,
) -> Result<Vec<Holiday>> {
    actor.require(Permission::OrgRead)?;
    let rows = sqlx::query_as::<_, HolidayRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {HOLIDAY_COLS} FROM holidays WHERE organization_id = ? ORDER BY date, name"
    )))
    .bind(actor.organization_id)
    .fetch_all(&store.pool)
    .await
    .map_err(db_err)?;
    Ok(rows
        .into_iter()
        .map(Holiday::from)
        .filter(|h| year.is_none_or(|y| h.date.year() == y))
        .filter(|h| legal_employer_id.is_none_or(|e| h.legal_employer_id.is_none_or(|x| x == e)))
        .collect())
}

/// Installs the US federal holidays for `year` (observed dates, paid). Needs `TimeOffConfigure`.
/// Idempotent: dates that already have a holiday for this scope are skipped. Returns the new ones.
pub async fn install_federal_holidays(
    store: &Store,
    actor: &Actor,
    year: i32,
    legal_employer_id: Option<Uuid>,
) -> Result<Vec<Holiday>> {
    actor.require(Permission::TimeOffConfigure)?;
    if !(1900..=2100).contains(&year) {
        return Err(field("year", "must be between 1900 and 2100"));
    }
    check_employer(store, actor, legal_employer_id).await?;
    let mut tx = store.begin().await?;
    let mut created = Vec::new();
    for (date, name) in us_federal_holidays(year) {
        if holiday_exists(&mut tx, actor.organization_id, legal_employer_id, date).await? {
            continue;
        }
        let h = Holiday {
            id: new_id(),
            organization_id: actor.organization_id,
            legal_employer_id,
            date,
            name: name.to_string(),
            paid: true,
        };
        insert_holiday(&mut tx, actor, &h).await?;
        created.push(h);
    }
    tx.commit().await.map_err(db_err)?;
    Ok(created)
}

// ---------- balances and ledger ----------

/// Balances are visible to the worker themself, to `TimeOffApprove` and to `PayRead`.
fn require_balance_read(actor: &Actor, worker_id: Uuid) -> Result<()> {
    if actor.is_self(worker_id)
        || actor.has(Permission::TimeOffApprove)
        || actor.has(Permission::PayRead)
    {
        return Ok(());
    }
    Err(Error::Forbidden("time_off_approve or pay_read".into()))
}

/// The balance of one type on a date: every ledger entry dated on or before `on`.
pub async fn balance(
    store: &Store,
    actor: &Actor,
    worker_id: Uuid,
    type_id: Uuid,
    on: NaiveDate,
) -> Result<i64> {
    require_balance_read(actor, worker_id)?;
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    let org = actor.organization_id;
    ensure_worker(&mut conn, org, worker_id).await?;
    load_type(&mut conn, org, type_id).await?;
    balance_in(&mut conn, org, worker_id, type_id, on).await
}

/// Balances of every active balance-tracking type on a date. Shown as `{"type": ..., "balance_minutes": ...}`.
pub async fn balances(
    store: &Store,
    actor: &Actor,
    worker_id: Uuid,
    on: NaiveDate,
) -> Result<Vec<TypeBalance>> {
    require_balance_read(actor, worker_id)?;
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    let org = actor.organization_id;
    ensure_worker(&mut conn, org, worker_id).await?;
    let mut out = Vec::new();
    for ty in load_types(&mut conn, org).await? {
        if !ty.active || !ty.tracks_balance {
            continue;
        }
        let balance_minutes = balance_in(&mut conn, org, worker_id, ty.id, on).await?;
        out.push(TypeBalance {
            time_off_type: ty,
            balance_minutes,
        });
    }
    Ok(out)
}

/// Every ledger entry of one worker and type, oldest first.
pub async fn ledger(
    store: &Store,
    actor: &Actor,
    worker_id: Uuid,
    type_id: Uuid,
) -> Result<Vec<LedgerEntry>> {
    require_balance_read(actor, worker_id)?;
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    let org = actor.organization_id;
    ensure_worker(&mut conn, org, worker_id).await?;
    load_type(&mut conn, org, type_id).await?;
    let rows = sqlx::query_as::<_, LedgerRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {LEDGER_COLS} FROM time_off_ledger
         WHERE organization_id = ? AND worker_id = ? AND type_id = ? ORDER BY date, created_at"
    )))
    .bind(org)
    .bind(worker_id)
    .bind(type_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;
    rows.into_iter().map(ledger_from_row).collect()
}

/// Manual correction of a balance, dated today. The note is required. Needs `TimeOffConfigure`.
/// Emits `time_off.balance_adjusted`.
pub async fn adjust_balance(
    store: &Store,
    actor: &Actor,
    worker_id: Uuid,
    input: AdjustBalance,
) -> Result<LedgerEntry> {
    actor.require(Permission::TimeOffConfigure)?;
    validate_adjust_balance(&input)?;
    let org = actor.organization_id;
    let mut tx = store.begin().await?;
    ensure_worker(&mut tx, org, worker_id).await?;
    let ty = load_type(&mut tx, org, input.type_id)
        .await
        .map_err(|_| field("type_id", "does not exist"))?;
    if !ty.tracks_balance {
        return Err(field("type_id", "does not track a balance"));
    }
    let entry = post(
        &mut tx,
        actor,
        Posting {
            worker_id,
            type_id: input.type_id,
            date: now().date_naive(),
            minutes: input.minutes,
            kind: LedgerKind::Adjustment,
            reference: None,
            note: Some(input.note.trim().to_string()),
        },
    )
    .await?;
    webhooks::emit(
        &mut tx,
        org,
        "time_off.balance_adjusted",
        serde_json::json!({
            "worker_id": worker_id,
            "type_id": input.type_id,
            "minutes": input.minutes,
            "ledger_entry_id": entry.id,
        }),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(entry)
}

// ---------- functions for other work packages (inside their transaction) ----------

/// Records time taken against a balance (WP-402 calls this when a request is approved).
/// `minutes` is the positive amount taken; the ledger stores it as a negative entry.
/// Checks the type tracks a balance and the worker exists. Does not check the balance is
/// sufficient: the request flow decides that. The caller has checked its permission.
pub async fn record_usage_in_tx(
    tx: &mut Tx,
    actor: &Actor,
    worker_id: Uuid,
    type_id: Uuid,
    date: NaiveDate,
    minutes: i64,
    reference: Option<String>,
) -> Result<LedgerEntry> {
    validate_usage_minutes(minutes)?;
    let org = actor.organization_id;
    ensure_worker(tx, org, worker_id).await?;
    let ty = load_type(tx, org, type_id).await?;
    if !ty.tracks_balance {
        return Err(field("type_id", "does not track a balance"));
    }
    post(
        tx,
        actor,
        Posting {
            worker_id,
            type_id,
            date,
            minutes: -minutes,
            kind: LedgerKind::Used,
            reference,
            note: None,
        },
    )
    .await
}

/// Accrues each applicable policy for one worker at a pay-period lock (WP-404 calls this).
/// Dated `period_end`. Accrual starts after the waiting period and stops at the cap. Idempotent:
/// a policy already accrued for this period is skipped, so a repeated lock adds nothing.
/// Returns the new entries. The caller has checked its permission.
pub async fn accrue_for_period_in_tx(
    tx: &mut Tx,
    actor: &Actor,
    worker_id: Uuid,
    period_end: NaiveDate,
    worked: Minutes,
) -> Result<Vec<LedgerEntry>> {
    let org = actor.organization_id;
    let w = ensure_worker(tx, org, worker_id).await?;
    let all = load_policies(tx, org).await?;
    let mut out = Vec::new();
    for p in hrms_core::time_off::policies_for(&all, w.worker_type, w.home_location_id) {
        if !accrual_started(w.start_date, p.waiting_days, period_end) {
            continue;
        }
        let ty = load_type(tx, org, p.type_id).await?;
        if !ty.tracks_balance {
            continue;
        }
        let balance = balance_in(tx, org, worker_id, p.type_id, period_end).await?;
        let minutes = accrue_for_hours(&p.accrual, worked, balance, p.cap_minutes);
        if minutes == 0 {
            continue;
        }
        let reference = format!("policy:{}:{}", p.id, period_end);
        if ledger_has_reference(tx, org, worker_id, p.type_id, &reference).await? {
            continue;
        }
        out.push(
            post(
                tx,
                actor,
                Posting {
                    worker_id,
                    type_id: p.type_id,
                    date: period_end,
                    minutes,
                    kind: LedgerKind::Accrual,
                    reference: Some(reference),
                    note: None,
                },
            )
            .await?,
        );
    }
    Ok(out)
}

// ---------- batch jobs (run by the daily loop as a system actor) ----------

/// Grants each annual-grant policy once per calendar year, on or after its grant date (`today`
/// decides). Idempotent per policy, worker and year. Returns the number of grants written.
pub async fn run_annual_grants(store: &Store, org: Uuid, today: NaiveDate) -> Result<usize> {
    let actor = Actor::system(org);
    let mut tx = store.begin().await?;
    let policies = load_policies(&mut tx, org).await?;
    let types: HashMap<Uuid, TimeOffType> = load_types(&mut tx, org)
        .await?
        .into_iter()
        .map(|t| (t.id, t))
        .collect();
    let workers = load_eligibility(&mut tx, org).await?;
    let mut count = 0;
    for p in policies.iter().filter(|p| p.active) {
        let AccrualMethod::AnnualGrant {
            minutes,
            grant_month,
            grant_day,
        } = p.accrual
        else {
            continue;
        };
        let Some(grant_date) = NaiveDate::from_ymd_opt(today.year(), grant_month, grant_day) else {
            continue;
        };
        if today < grant_date || !types.get(&p.type_id).is_some_and(|t| t.tracks_balance) {
            continue;
        }
        for (worker_id, w) in &workers {
            if hrms_core::time_off::policies_for(
                std::slice::from_ref(p),
                w.worker_type,
                w.home_location_id,
            )
            .is_empty()
                || !accrual_started(w.start_date, p.waiting_days, today)
            {
                continue;
            }
            let reference = format!("policy:{}:grant:{}", p.id, today.year());
            if ledger_has_reference(&mut tx, org, *worker_id, p.type_id, &reference).await? {
                continue;
            }
            let balance = balance_in(&mut tx, org, *worker_id, p.type_id, today).await?;
            let amount = match p.cap_minutes {
                Some(cap) => minutes.min((cap - balance).max(0)),
                None => minutes,
            };
            if amount <= 0 {
                continue;
            }
            post(
                &mut tx,
                &actor,
                Posting {
                    worker_id: *worker_id,
                    type_id: p.type_id,
                    date: today,
                    minutes: amount,
                    kind: LedgerKind::Grant,
                    reference: Some(reference),
                    note: None,
                },
            )
            .await?;
            count += 1;
        }
    }
    tx.commit().await.map_err(db_err)?;
    Ok(count)
}

/// Expires balance above each type's carryover limit at the end of `year`. The limit is the
/// smallest carryover among the type's active policies that set one; if none sets one, nothing
/// expires. Idempotent per worker, type and year. Returns the number of expiry entries written.
pub async fn run_year_end(store: &Store, org: Uuid, year: i32) -> Result<usize> {
    let Some(year_end) = NaiveDate::from_ymd_opt(year, 12, 31) else {
        return Ok(0);
    };
    let actor = Actor::system(org);
    let mut tx = store.begin().await?;
    let policies = load_policies(&mut tx, org).await?;
    let types: HashMap<Uuid, TimeOffType> = load_types(&mut tx, org)
        .await?
        .into_iter()
        .map(|t| (t.id, t))
        .collect();
    let pairs: Vec<(Uuid, Uuid)> = sqlx::query_as(
        "SELECT DISTINCT worker_id, type_id FROM time_off_ledger WHERE organization_id = ? AND date <= ?",
    )
    .bind(org)
    .bind(year_end)
    .fetch_all(&mut *tx)
    .await
    .map_err(db_err)?;
    let mut count = 0;
    for (worker_id, type_id) in pairs {
        if !types.get(&type_id).is_some_and(|t| t.tracks_balance) {
            continue;
        }
        let carry = policies
            .iter()
            .filter(|p| p.active && p.type_id == type_id)
            .filter_map(|p| p.carryover_minutes)
            .min();
        let balance = balance_in(&mut tx, org, worker_id, type_id, year_end).await?;
        let expired = year_end_carryover(balance, carry);
        if expired <= 0 {
            continue;
        }
        let reference = format!("year_end:{year}");
        if ledger_has_reference(&mut tx, org, worker_id, type_id, &reference).await? {
            continue;
        }
        post(
            &mut tx,
            &actor,
            Posting {
                worker_id,
                type_id,
                date: year_end,
                minutes: -expired,
                kind: LedgerKind::Expired,
                reference: Some(reference),
                note: None,
            },
        )
        .await?;
        count += 1;
    }
    tx.commit().await.map_err(db_err)?;
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audit::{AuditQuery, list as audit_list};
    use crate::testing::{actor_with, setup};
    use hrms_core::auth::AccessRole;
    use hrms_core::organization::{Address, NewLegalEmployer, NewWorkLocation};
    use hrms_core::workers::{NewWorker, WorkerStatus};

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
        store: Store,
        owner: Actor,
        employer: Uuid,
        location: Uuid,
    }

    async fn fixture() -> Fixture {
        let (store, owner) = setup().await;
        let e = organization::create_legal_employer(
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
        let l = organization::create_work_location(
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
        Fixture {
            store,
            owner,
            employer: e.id,
            location: l.id,
        }
    }

    async fn worker(f: &Fixture, start: Option<NaiveDate>, location: Option<Uuid>) -> Uuid {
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
                flsa_status: Some(hrms_core::workers::FlsaStatus::NonExempt),
                contractor_entity: None,
                business_name: None,
                start_date: start,
                end_date: None,
            },
        )
        .await
        .unwrap()
        .id
    }

    async fn vacation(f: &Fixture) -> TimeOffType {
        create_time_off_type(
            &f.store,
            &f.owner,
            NewTimeOffType {
                name: "Vacation".into(),
                code: "VAC".into(),
                paid: true,
                tracks_balance: true,
            },
        )
        .await
        .unwrap()
    }

    fn policy_input(type_id: Uuid, accrual: AccrualMethod) -> NewTimeOffPolicy {
        NewTimeOffPolicy {
            type_id,
            name: "Accrual".into(),
            worker_types: vec![WorkerType::Employee],
            location_ids: vec![],
            accrual,
            cap_minutes: None,
            carryover_minutes: None,
            waiting_days: 0,
        }
    }

    async fn accrue(f: &Fixture, worker_id: Uuid, period_end: NaiveDate, worked: i64) -> usize {
        let mut tx = f.store.begin().await.unwrap();
        let n = accrue_for_period_in_tx(&mut tx, &f.owner, worker_id, period_end, Minutes(worked))
            .await
            .unwrap()
            .len();
        tx.commit().await.unwrap();
        n
    }

    #[tokio::test]
    async fn type_create_get_list_update_with_audit() {
        let f = fixture().await;
        let t = vacation(&f).await;
        assert_eq!(
            get_time_off_type(&f.store, &f.owner, t.id).await.unwrap(),
            t
        );
        assert_eq!(
            list_time_off_types(&f.store, &f.owner).await.unwrap().len(),
            1
        );
        let u = update_time_off_type(
            &f.store,
            &f.owner,
            t.id,
            UpdateTimeOffType {
                name: Some("Paid vacation".into()),
                active: Some(false),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(u.name, "Paid vacation");
        assert!(!u.active);
        assert_eq!(u.code, "VAC", "code cannot change");

        let log = audit_list(
            &f.store,
            &f.owner,
            &AuditQuery {
                entity_id: Some(t.id),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(
            log.iter().map(|l| l.action.as_str()).collect::<Vec<_>>(),
            ["update", "create"]
        );
    }

    #[tokio::test]
    async fn type_validation_and_duplicate_code() {
        let f = fixture().await;
        let bad = NewTimeOffType {
            name: "x".into(),
            code: "vac".into(),
            paid: true,
            tracks_balance: true,
        };
        assert!(matches!(
            create_time_off_type(&f.store, &f.owner, bad).await,
            Err(Error::Validation(_))
        ));
        vacation(&f).await;
        let dup = NewTimeOffType {
            name: "Other".into(),
            code: "VAC".into(),
            paid: true,
            tracks_balance: true,
        };
        assert!(matches!(
            create_time_off_type(&f.store, &f.owner, dup).await,
            Err(Error::Conflict(_))
        ));
    }

    #[tokio::test]
    async fn type_permissions_and_other_org() {
        let f = fixture().await;
        let t = vacation(&f).await;
        let manager = actor_with(&f.store, &f.owner, &[AccessRole::Manager]).await;
        assert!(matches!(
            create_time_off_type(
                &f.store,
                &manager,
                NewTimeOffType {
                    name: "Sick".into(),
                    code: "SICK".into(),
                    paid: true,
                    tracks_balance: true,
                },
            )
            .await,
            Err(Error::Forbidden(_))
        ));
        // Any org role with OrgRead may read setup.
        assert!(get_time_off_type(&f.store, &manager, t.id).await.is_ok());
        let other = Actor {
            organization_id: hrms_core::ids::new_id(),
            ..f.owner.clone()
        };
        assert!(matches!(
            get_time_off_type(&f.store, &other, t.id).await,
            Err(Error::NotFound(_))
        ));
        assert!(
            list_time_off_types(&f.store, &other)
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn policy_checks_type_locations_and_accrual_fit() {
        let f = fixture().await;
        let vac = vacation(&f).await;
        let unpaid = create_time_off_type(
            &f.store,
            &f.owner,
            NewTimeOffType {
                name: "Unlimited".into(),
                code: "UNL".into(),
                paid: false,
                tracks_balance: false,
            },
        )
        .await
        .unwrap();

        let missing_type = create_time_off_policy(
            &f.store,
            &f.owner,
            policy_input(Uuid::nil(), AccrualMethod::None),
        )
        .await;
        let Err(Error::Validation(errs)) = missing_type else {
            panic!("missing type must fail")
        };
        assert_eq!(errs[0].field, "type_id");

        let accrues_untracked = create_time_off_policy(
            &f.store,
            &f.owner,
            policy_input(unpaid.id, AccrualMethod::PerPayPeriod { minutes: 60 }),
        )
        .await;
        assert!(matches!(accrues_untracked, Err(Error::Validation(_))));

        let mut bad_loc = policy_input(vac.id, AccrualMethod::None);
        bad_loc.location_ids = vec![hrms_core::ids::new_id()];
        let Err(Error::Validation(errs)) =
            create_time_off_policy(&f.store, &f.owner, bad_loc).await
        else {
            panic!("unknown location must fail")
        };
        assert_eq!(errs[0].field, "location_ids");

        let mut ok = policy_input(
            vac.id,
            AccrualMethod::PerHourWorked {
                minutes_per_hour_worked: 2,
            },
        );
        ok.location_ids = vec![f.location];
        ok.cap_minutes = Some(4800);
        ok.carryover_minutes = Some(2400);
        let p = create_time_off_policy(&f.store, &f.owner, ok)
            .await
            .unwrap();
        assert_eq!(
            get_time_off_policy(&f.store, &f.owner, p.id).await.unwrap(),
            p
        );

        // Null clears the cap; absent keeps the carryover.
        let u = update_time_off_policy(
            &f.store,
            &f.owner,
            p.id,
            serde_json::from_str(r#"{"cap_minutes": null, "waiting_days": 30}"#).unwrap(),
        )
        .await
        .unwrap();
        assert_eq!(u.cap_minutes, None);
        assert_eq!(u.carryover_minutes, Some(2400));
        assert_eq!(u.waiting_days, 30);
        assert_eq!(u.location_ids, vec![f.location]);
        assert_eq!(
            list_time_off_policies(&f.store, &f.owner)
                .await
                .unwrap()
                .len(),
            1
        );
    }

    #[tokio::test]
    async fn holidays_install_is_idempotent_and_scoped() {
        let f = fixture().await;
        let made = install_federal_holidays(&f.store, &f.owner, 2026, None)
            .await
            .unwrap();
        assert_eq!(made.len(), 11);
        assert!(
            made.iter()
                .any(|h| h.date == d(2026, 7, 3) && h.name == "Independence Day")
        );
        let again = install_federal_holidays(&f.store, &f.owner, 2026, None)
            .await
            .unwrap();
        assert!(again.is_empty(), "second install adds nothing");
        assert_eq!(
            list_holidays(&f.store, &f.owner, Some(2026), None)
                .await
                .unwrap()
                .len(),
            11
        );

        // A holiday for one employer does not collide with the every-employer one on the same date.
        let mine = create_holiday(
            &f.store,
            &f.owner,
            NewHoliday {
                legal_employer_id: Some(f.employer),
                date: d(2026, 7, 3),
                name: "Studio day off".into(),
                paid: true,
            },
        )
        .await
        .unwrap();
        assert_eq!(mine.legal_employer_id, Some(f.employer));
        let dup = create_holiday(
            &f.store,
            &f.owner,
            NewHoliday {
                legal_employer_id: None,
                date: d(2026, 7, 3),
                name: "Again".into(),
                paid: true,
            },
        )
        .await;
        assert!(matches!(dup, Err(Error::Conflict(_))));

        let for_employer = list_holidays(&f.store, &f.owner, Some(2026), Some(f.employer))
            .await
            .unwrap();
        assert_eq!(for_employer.len(), 12);

        let unknown = create_holiday(
            &f.store,
            &f.owner,
            NewHoliday {
                legal_employer_id: Some(hrms_core::ids::new_id()),
                date: d(2026, 12, 24),
                name: "Eve".into(),
                paid: true,
            },
        )
        .await;
        assert!(matches!(unknown, Err(Error::Validation(_))));

        let manager = actor_with(&f.store, &f.owner, &[AccessRole::Manager]).await;
        assert!(matches!(
            install_federal_holidays(&f.store, &manager, 2027, None).await,
            Err(Error::Forbidden(_))
        ));
        assert!(matches!(
            install_federal_holidays(&f.store, &f.owner, 1800, None).await,
            Err(Error::Validation(_))
        ));
    }

    #[tokio::test]
    async fn adjust_needs_note_and_moves_balance() {
        let f = fixture().await;
        let vac = vacation(&f).await;
        let w = worker(&f, None, None).await;
        let no_note = adjust_balance(
            &f.store,
            &f.owner,
            w,
            AdjustBalance {
                type_id: vac.id,
                minutes: 600,
                note: "  ".into(),
            },
        )
        .await;
        assert!(matches!(no_note, Err(Error::Validation(_))));

        let entry = adjust_balance(
            &f.store,
            &f.owner,
            w,
            AdjustBalance {
                type_id: vac.id,
                minutes: 600,
                note: "Opening balance from old system".into(),
            },
        )
        .await
        .unwrap();
        assert_eq!(entry.kind, LedgerKind::Adjustment);
        assert_eq!(entry.created_by, f.owner.user_id);

        let today = now().date_naive();
        assert_eq!(
            balance(&f.store, &f.owner, w, vac.id, today).await.unwrap(),
            600
        );
        assert_eq!(
            balance(&f.store, &f.owner, w, vac.id, today.pred_opt().unwrap())
                .await
                .unwrap(),
            0,
            "balance on an earlier date excludes today's entry"
        );
        adjust_balance(
            &f.store,
            &f.owner,
            w,
            AdjustBalance {
                type_id: vac.id,
                minutes: -120,
                note: "Correction".into(),
            },
        )
        .await
        .unwrap();
        assert_eq!(
            ledger(&f.store, &f.owner, w, vac.id).await.unwrap().len(),
            2
        );
        assert_eq!(
            balance(&f.store, &f.owner, w, vac.id, today).await.unwrap(),
            480
        );

        let manager = actor_with(&f.store, &f.owner, &[AccessRole::Manager]).await;
        assert!(matches!(
            adjust_balance(
                &f.store,
                &manager,
                w,
                AdjustBalance {
                    type_id: vac.id,
                    minutes: 60,
                    note: "Nope".into(),
                },
            )
            .await,
            Err(Error::Forbidden(_))
        ));
    }

    #[tokio::test]
    async fn adjust_rejects_untracked_type_and_missing_worker() {
        let f = fixture().await;
        let unpaid = create_time_off_type(
            &f.store,
            &f.owner,
            NewTimeOffType {
                name: "Unlimited".into(),
                code: "UNL".into(),
                paid: false,
                tracks_balance: false,
            },
        )
        .await
        .unwrap();
        let w = worker(&f, None, None).await;
        let untracked = adjust_balance(
            &f.store,
            &f.owner,
            w,
            AdjustBalance {
                type_id: unpaid.id,
                minutes: 60,
                note: "x".into(),
            },
        )
        .await;
        assert!(matches!(untracked, Err(Error::Validation(_))));
        let no_worker = adjust_balance(
            &f.store,
            &f.owner,
            hrms_core::ids::new_id(),
            AdjustBalance {
                type_id: unpaid.id,
                minutes: 60,
                note: "x".into(),
            },
        )
        .await;
        assert!(matches!(no_worker, Err(Error::NotFound("worker"))));
    }

    #[tokio::test]
    async fn balance_visibility_self_approver_and_other_org() {
        let f = fixture().await;
        let vac = vacation(&f).await;
        let sick = create_time_off_type(
            &f.store,
            &f.owner,
            NewTimeOffType {
                name: "Unlimited".into(),
                code: "UNL".into(),
                paid: false,
                tracks_balance: false,
            },
        )
        .await
        .unwrap();
        let w = worker(&f, None, None).await;
        adjust_balance(
            &f.store,
            &f.owner,
            w,
            AdjustBalance {
                type_id: vac.id,
                minutes: 480,
                note: "Start".into(),
            },
        )
        .await
        .unwrap();
        let today = now().date_naive();

        // The worker reads their own balances; untracked types are not listed.
        let me = Actor {
            worker_id: Some(w),
            ..actor_with(&f.store, &f.owner, &[AccessRole::Employee]).await
        };
        let list = balances(&f.store, &me, w, today).await.unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].time_off_type.id, vac.id);
        assert_eq!(list[0].balance_minutes, 480);
        assert!(list.iter().all(|b| b.time_off_type.id != sick.id));

        // Another employee cannot read it.
        let other = actor_with(&f.store, &f.owner, &[AccessRole::Employee]).await;
        assert!(matches!(
            balances(&f.store, &other, w, today).await,
            Err(Error::Forbidden(_))
        ));
        // A manager holds TimeOffApprove and can read it.
        let manager = actor_with(&f.store, &f.owner, &[AccessRole::Manager]).await;
        assert_eq!(
            balance(&f.store, &manager, w, vac.id, today).await.unwrap(),
            480
        );
        // Another organization sees nothing.
        let outsider = Actor {
            organization_id: hrms_core::ids::new_id(),
            ..f.owner.clone()
        };
        assert!(matches!(
            balances(&f.store, &outsider, w, today).await,
            Err(Error::NotFound("worker"))
        ));
    }

    #[tokio::test]
    async fn accrual_per_hour_waits_then_is_idempotent() {
        let f = fixture().await;
        let vac = vacation(&f).await;
        create_time_off_policy(
            &f.store,
            &f.owner,
            NewTimeOffPolicy {
                waiting_days: 30,
                ..policy_input(
                    vac.id,
                    AccrualMethod::PerHourWorked {
                        minutes_per_hour_worked: 2,
                    },
                )
            },
        )
        .await
        .unwrap();
        let early = worker(&f, Some(d(2026, 6, 20)), None).await;
        let ready = worker(&f, Some(d(2026, 1, 1)), None).await;
        let period_end = d(2026, 6, 30);

        // Hired June 20 with a 30-day wait: no accrual by June 30.
        assert_eq!(accrue(&f, early, period_end, 2400).await, 0);
        // Hired Jan 1: 40 hours at 2 minutes per hour = 80 minutes.
        assert_eq!(accrue(&f, ready, period_end, 2400).await, 1);
        assert_eq!(
            balance(&f.store, &f.owner, ready, vac.id, period_end)
                .await
                .unwrap(),
            80
        );
        // Locking the same period again adds nothing.
        assert_eq!(accrue(&f, ready, period_end, 2400).await, 0);
        assert_eq!(
            balance(&f.store, &f.owner, ready, vac.id, period_end)
                .await
                .unwrap(),
            80
        );
    }

    #[tokio::test]
    async fn accrual_stops_at_cap() {
        let f = fixture().await;
        let vac = vacation(&f).await;
        let mut input = policy_input(
            vac.id,
            AccrualMethod::PerHourWorked {
                minutes_per_hour_worked: 2,
            },
        );
        input.cap_minutes = Some(100);
        create_time_off_policy(&f.store, &f.owner, input)
            .await
            .unwrap();
        let w = worker(&f, Some(d(2025, 1, 1)), None).await;
        assert_eq!(accrue(&f, w, d(2026, 6, 15), 2400).await, 1);
        assert_eq!(accrue(&f, w, d(2026, 6, 30), 2400).await, 1);
        assert_eq!(
            balance(&f.store, &f.owner, w, vac.id, d(2026, 6, 30))
                .await
                .unwrap(),
            100,
            "80 then the 20 left under the cap"
        );
        assert_eq!(accrue(&f, w, d(2026, 7, 15), 2400).await, 0);
    }

    #[tokio::test]
    async fn accrual_respects_worker_type_and_location() {
        let f = fixture().await;
        let vac = vacation(&f).await;
        let other_loc = organization::create_work_location(
            &f.store,
            &f.owner,
            NewWorkLocation {
                legal_employer_id: f.employer,
                name: "Annex".into(),
                address: addr(),
                time_zone: "America/New_York".into(),
            },
        )
        .await
        .unwrap();
        let mut input = policy_input(vac.id, AccrualMethod::PerPayPeriod { minutes: 240 });
        input.location_ids = vec![f.location];
        create_time_off_policy(&f.store, &f.owner, input)
            .await
            .unwrap();

        let at_hq = worker(&f, Some(d(2025, 1, 1)), Some(f.location)).await;
        let at_annex = worker(&f, Some(d(2025, 1, 1)), Some(other_loc.id)).await;
        assert_eq!(accrue(&f, at_hq, d(2026, 6, 30), 60).await, 1);
        assert_eq!(accrue(&f, at_annex, d(2026, 6, 30), 60).await, 0);
        // Per pay period: nothing worked, nothing earned.
        assert_eq!(accrue(&f, at_hq, d(2026, 7, 14), 0).await, 0);
    }

    #[tokio::test]
    async fn annual_grant_runs_once_per_year() {
        let f = fixture().await;
        let vac = vacation(&f).await;
        create_time_off_policy(
            &f.store,
            &f.owner,
            policy_input(
                vac.id,
                AccrualMethod::AnnualGrant {
                    minutes: 480,
                    grant_month: 1,
                    grant_day: 1,
                },
            ),
        )
        .await
        .unwrap();
        let w = worker(&f, Some(d(2025, 6, 1)), None).await;

        assert_eq!(
            run_annual_grants(&f.store, f.owner.organization_id, d(2026, 1, 1))
                .await
                .unwrap(),
            1
        );
        assert_eq!(
            run_annual_grants(&f.store, f.owner.organization_id, d(2026, 1, 1))
                .await
                .unwrap(),
            0
        );
        assert_eq!(
            run_annual_grants(&f.store, f.owner.organization_id, d(2026, 6, 1))
                .await
                .unwrap(),
            0
        );
        assert_eq!(
            balance(&f.store, &f.owner, w, vac.id, d(2026, 6, 1))
                .await
                .unwrap(),
            480
        );
        // Next year's grant is a new entry.
        assert_eq!(
            run_annual_grants(&f.store, f.owner.organization_id, d(2027, 1, 1))
                .await
                .unwrap(),
            1
        );
        assert_eq!(
            balance(&f.store, &f.owner, w, vac.id, d(2027, 1, 1))
                .await
                .unwrap(),
            960
        );
    }

    #[tokio::test]
    async fn annual_grant_waits_for_its_date() {
        let f = fixture().await;
        let vac = vacation(&f).await;
        create_time_off_policy(
            &f.store,
            &f.owner,
            policy_input(
                vac.id,
                AccrualMethod::AnnualGrant {
                    minutes: 480,
                    grant_month: 7,
                    grant_day: 1,
                },
            ),
        )
        .await
        .unwrap();
        worker(&f, Some(d(2025, 6, 1)), None).await;
        let org = f.owner.organization_id;
        assert_eq!(
            run_annual_grants(&f.store, org, d(2026, 6, 30))
                .await
                .unwrap(),
            0
        );
        assert_eq!(
            run_annual_grants(&f.store, org, d(2026, 7, 1))
                .await
                .unwrap(),
            1
        );
    }

    #[tokio::test]
    async fn year_end_expires_only_above_carryover() {
        let f = fixture().await;
        let vac = vacation(&f).await;
        let mut input = policy_input(vac.id, AccrualMethod::PerPayPeriod { minutes: 1000 });
        input.carryover_minutes = Some(300);
        create_time_off_policy(&f.store, &f.owner, input)
            .await
            .unwrap();
        let w = worker(&f, Some(d(2025, 1, 1)), None).await;
        assert_eq!(accrue(&f, w, d(2026, 12, 31), 60).await, 1);

        let org = f.owner.organization_id;
        assert_eq!(run_year_end(&f.store, org, 2026).await.unwrap(), 1);
        assert_eq!(
            balance(&f.store, &f.owner, w, vac.id, d(2026, 12, 31))
                .await
                .unwrap(),
            300
        );
        assert_eq!(
            run_year_end(&f.store, org, 2026).await.unwrap(),
            0,
            "idempotent"
        );
        let entries = ledger(&f.store, &f.owner, w, vac.id).await.unwrap();
        assert_eq!(entries.last().unwrap().kind, LedgerKind::Expired);
        assert_eq!(entries.last().unwrap().minutes, -700);
    }

    #[tokio::test]
    async fn year_end_without_limit_expires_nothing() {
        let f = fixture().await;
        let vac = vacation(&f).await;
        create_time_off_policy(
            &f.store,
            &f.owner,
            policy_input(vac.id, AccrualMethod::PerPayPeriod { minutes: 1000 }),
        )
        .await
        .unwrap();
        let w = worker(&f, Some(d(2025, 1, 1)), None).await;
        accrue(&f, w, d(2026, 12, 31), 60).await;
        assert_eq!(
            run_year_end(&f.store, f.owner.organization_id, 2026)
                .await
                .unwrap(),
            0
        );
    }

    #[tokio::test]
    async fn usage_in_transaction_debits_and_checks_input() {
        let f = fixture().await;
        let vac = vacation(&f).await;
        let w = worker(&f, None, None).await;
        adjust_balance(
            &f.store,
            &f.owner,
            w,
            AdjustBalance {
                type_id: vac.id,
                minutes: 960,
                note: "Start".into(),
            },
        )
        .await
        .unwrap();
        let today = now().date_naive();

        let mut tx = f.store.begin().await.unwrap();
        let e = record_usage_in_tx(
            &mut tx,
            &f.owner,
            w,
            vac.id,
            today,
            480,
            Some("request:abc".into()),
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        assert_eq!(e.minutes, -480);
        assert_eq!(e.kind, LedgerKind::Used);
        assert_eq!(e.reference.as_deref(), Some("request:abc"));
        assert_eq!(
            balance(&f.store, &f.owner, w, vac.id, today).await.unwrap(),
            480
        );

        let mut tx = f.store.begin().await.unwrap();
        assert!(matches!(
            record_usage_in_tx(&mut tx, &f.owner, w, vac.id, today, 0, None).await,
            Err(Error::Validation(_))
        ));
    }

    #[tokio::test]
    async fn balance_of_missing_type_is_not_found() {
        let f = fixture().await;
        let w = worker(&f, None, None).await;
        assert!(matches!(
            balance(
                &f.store,
                &f.owner,
                w,
                hrms_core::ids::new_id(),
                d(2026, 1, 1)
            )
            .await,
            Err(Error::NotFound(TYPE))
        ));
    }
}
