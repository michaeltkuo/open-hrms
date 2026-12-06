//! Worker services (WP-103): the person record, encrypted sensitive data, and the employment-change
//! entry point used by personnel actions (WP-104). Follows the shape of `organization.rs`.
use chrono::{DateTime, NaiveDate, Utc};
use hrms_core::auth::{Actor, Permission};
use hrms_core::ids::new_id;
use hrms_core::organization::Address;
use hrms_core::workers::*;
use hrms_core::{Error, FieldError, Result};
use serde::Serialize;
use sqlx::sqlite::SqliteConnection;
use uuid::Uuid;

use crate::Store;
use crate::audit;
use crate::crypto::Crypto;
use crate::db::{Tx, db_err, now};

const WORKER: &str = "worker";

// ---------- row mapping ----------

#[derive(sqlx::FromRow)]
struct WorkerRow {
    id: Uuid,
    organization_id: Uuid,
    legal_first_name: String,
    legal_middle_name: Option<String>,
    legal_last_name: String,
    preferred_name: Option<String>,
    email: Option<String>,
    phone: Option<String>,
    address_line1: Option<String>,
    address_line2: Option<String>,
    address_city: Option<String>,
    address_state: Option<String>,
    address_postal_code: Option<String>,
    custom_fields: String,
    worker_type: String,
    status: String,
    legal_employer_id: Uuid,
    home_location_id: Option<Uuid>,
    department_id: Option<Uuid>,
    manager_id: Option<Uuid>,
    flsa_status: Option<String>,
    contractor_entity: Option<String>,
    business_name: Option<String>,
    start_date: Option<NaiveDate>,
    end_date: Option<NaiveDate>,
    tin_last4: Option<String>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

const WORKER_COLS: &str = "id, organization_id, legal_first_name, legal_middle_name, legal_last_name, preferred_name, email, phone, address_line1, address_line2, address_city, address_state, address_postal_code, custom_fields, worker_type, status, legal_employer_id, home_location_id, department_id, manager_id, flsa_status, contractor_entity, business_name, start_date, end_date, tin_last4, created_at, updated_at";

/// A stored enum value the code does not know. Only possible if the database was edited by hand.
fn bad_value(field: &str, value: &str) -> Error {
    Error::internal(format!("unknown {field} in database: {value}"))
}

impl TryFrom<WorkerRow> for Worker {
    type Error = Error;

    fn try_from(r: WorkerRow) -> Result<Self> {
        let address = match (
            r.address_line1,
            r.address_city,
            r.address_state,
            r.address_postal_code,
        ) {
            (Some(line1), Some(city), Some(state), Some(postal_code)) => Some(Address {
                line1,
                line2: r.address_line2,
                city,
                state,
                postal_code,
            }),
            _ => None,
        };
        let custom_fields = serde_json::from_str(&r.custom_fields).map_err(Error::internal)?;
        let worker_type = WorkerType::parse(&r.worker_type)
            .ok_or_else(|| bad_value("worker_type", &r.worker_type))?;
        let status =
            WorkerStatus::parse(&r.status).ok_or_else(|| bad_value("status", &r.status))?;
        let flsa_status = r
            .flsa_status
            .as_deref()
            .map(|s| FlsaStatus::parse(s).ok_or_else(|| bad_value("flsa_status", s)))
            .transpose()?;
        let contractor_entity = r
            .contractor_entity
            .as_deref()
            .map(|s| ContractorEntity::parse(s).ok_or_else(|| bad_value("contractor_entity", s)))
            .transpose()?;
        Ok(Worker {
            id: r.id,
            organization_id: r.organization_id,
            legal_first_name: r.legal_first_name,
            legal_middle_name: r.legal_middle_name,
            legal_last_name: r.legal_last_name,
            preferred_name: r.preferred_name,
            email: r.email,
            phone: r.phone,
            address,
            custom_fields,
            worker_type,
            status,
            legal_employer_id: r.legal_employer_id,
            home_location_id: r.home_location_id,
            department_id: r.department_id,
            manager_id: r.manager_id,
            flsa_status,
            contractor_entity,
            business_name: r.business_name,
            start_date: r.start_date,
            end_date: r.end_date,
            tin_last4: r.tin_last4,
            created_at: r.created_at,
            updated_at: r.updated_at,
        })
    }
}

/// Stores the worker's columns. `$1` is the worker itself; column order matches `WORKER_COLS`.
async fn insert_worker(conn: &mut SqliteConnection, w: &Worker) -> Result<()> {
    let placeholders = WORKER_COLS
        .split(',')
        .map(|_| "?")
        .collect::<Vec<_>>()
        .join(", ");
    let sql = format!("INSERT INTO workers ({WORKER_COLS}) VALUES ({placeholders})");
    let a = w.address.as_ref();
    sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(w.id)
        .bind(w.organization_id)
        .bind(&w.legal_first_name)
        .bind(&w.legal_middle_name)
        .bind(&w.legal_last_name)
        .bind(&w.preferred_name)
        .bind(&w.email)
        .bind(&w.phone)
        .bind(a.map(|a| a.line1.as_str()))
        .bind(a.and_then(|a| a.line2.as_deref()))
        .bind(a.map(|a| a.city.as_str()))
        .bind(a.map(|a| a.state.as_str()))
        .bind(a.map(|a| a.postal_code.as_str()))
        .bind(custom_json(w)?)
        .bind(w.worker_type.as_str())
        .bind(w.status.as_str())
        .bind(w.legal_employer_id)
        .bind(w.home_location_id)
        .bind(w.department_id)
        .bind(w.manager_id)
        .bind(w.flsa_status.map(FlsaStatus::as_str))
        .bind(w.contractor_entity.map(ContractorEntity::as_str))
        .bind(&w.business_name)
        .bind(w.start_date)
        .bind(w.end_date)
        .bind(&w.tin_last4)
        .bind(w.created_at)
        .bind(w.updated_at)
        .execute(&mut *conn)
        .await
        .map_err(db_err)?;
    Ok(())
}

/// Writes every mutable column of an existing worker. Identity and `created_at` never change.
async fn update_worker_row(conn: &mut SqliteConnection, w: &Worker) -> Result<()> {
    let a = w.address.as_ref();
    sqlx::query(
        "UPDATE workers SET legal_first_name = ?, legal_middle_name = ?, legal_last_name = ?, preferred_name = ?,
         email = ?, phone = ?, address_line1 = ?, address_line2 = ?, address_city = ?, address_state = ?,
         address_postal_code = ?, custom_fields = ?, worker_type = ?, status = ?, legal_employer_id = ?,
         home_location_id = ?, department_id = ?, manager_id = ?, flsa_status = ?, contractor_entity = ?,
         business_name = ?, start_date = ?, end_date = ?, tin_last4 = ?, updated_at = ?
         WHERE organization_id = ? AND id = ?",
    )
    .bind(&w.legal_first_name)
    .bind(&w.legal_middle_name)
    .bind(&w.legal_last_name)
    .bind(&w.preferred_name)
    .bind(&w.email)
    .bind(&w.phone)
    .bind(a.map(|a| a.line1.as_str()))
    .bind(a.and_then(|a| a.line2.as_deref()))
    .bind(a.map(|a| a.city.as_str()))
    .bind(a.map(|a| a.state.as_str()))
    .bind(a.map(|a| a.postal_code.as_str()))
    .bind(custom_json(w)?)
    .bind(w.worker_type.as_str())
    .bind(w.status.as_str())
    .bind(w.legal_employer_id)
    .bind(w.home_location_id)
    .bind(w.department_id)
    .bind(w.manager_id)
    .bind(w.flsa_status.map(FlsaStatus::as_str))
    .bind(w.contractor_entity.map(ContractorEntity::as_str))
    .bind(&w.business_name)
    .bind(w.start_date)
    .bind(w.end_date)
    .bind(&w.tin_last4)
    .bind(w.updated_at)
    .bind(w.organization_id)
    .bind(w.id)
    .execute(&mut *conn)
    .await
    .map_err(db_err)?;
    Ok(())
}

fn custom_json(w: &Worker) -> Result<String> {
    serde_json::to_string(&w.custom_fields).map_err(Error::internal)
}

/// Loads a worker in the organization. No permission check: callers check first.
async fn load_worker(conn: &mut SqliteConnection, org: Uuid, id: Uuid) -> Result<Worker> {
    sqlx::query_as::<_, WorkerRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {WORKER_COLS} FROM workers WHERE organization_id = ? AND id = ?"
    )))
    .bind(org)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)?
    .map(Worker::try_from)
    .transpose()?
    .ok_or(Error::NotFound(WORKER))
}

/// Whether `id` is a row of `table` in the organization. `table` is always a constant.
async fn exists(conn: &mut SqliteConnection, table: &str, org: Uuid, id: Uuid) -> Result<bool> {
    let n = sqlx::query_scalar::<_, i64>(sqlx::AssertSqlSafe(format!(
        "SELECT COUNT(*) FROM {table} WHERE organization_id = ? AND id = ?"
    )))
    .bind(org)
    .bind(id)
    .fetch_one(&mut *conn)
    .await
    .map_err(db_err)?;
    Ok(n > 0)
}

/// Checks that the referenced legal employer, home location and manager exist in the organization.
/// Each missing one is a field error on that field.
async fn check_refs(
    conn: &mut SqliteConnection,
    org: Uuid,
    legal_employer_id: Uuid,
    home_location_id: Option<Uuid>,
    department_id: Option<Uuid>,
    manager_id: Option<Uuid>,
) -> Result<()> {
    let mut errs = Vec::new();
    if !exists(&mut *conn, "legal_employers", org, legal_employer_id).await? {
        errs.push(FieldError::new("legal_employer_id", "does not exist"));
    }
    if let Some(id) = home_location_id
        && !exists(&mut *conn, "work_locations", org, id).await?
    {
        errs.push(FieldError::new("home_location_id", "does not exist"));
    }
    if let Some(id) = department_id
        && !exists(&mut *conn, "departments", org, id).await?
    {
        errs.push(FieldError::new("department_id", "does not exist"));
    }
    if let Some(id) = manager_id
        && !exists(&mut *conn, "workers", org, id).await?
    {
        errs.push(FieldError::new("manager_id", "does not exist"));
    }
    if errs.is_empty() {
        Ok(())
    } else {
        Err(Error::Validation(errs))
    }
}

/// Checks custom field values against the organization's active worker field definitions (WP-105).
/// Runs before the transaction opens: it reads through the pool.
async fn validate_custom_fields(
    store: &Store,
    org: Uuid,
    values: &serde_json::Map<String, serde_json::Value>,
) -> Result<()> {
    let defs = crate::custom_fields::active_defs_for(
        store,
        org,
        hrms_core::custom_fields::CustomEntity::Worker,
    )
    .await?;
    hrms_core::custom_fields::validate_values(&defs, values)
}

fn trim_opt(s: Option<String>) -> Option<String> {
    s.map(|s| s.trim().to_string())
}

/// Escapes LIKE wildcards so that user input matches literally.
fn escape_like(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if matches!(c, '\\' | '%' | '_') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

// ---------- create, read, list, profile ----------

/// Creates a worker with its employment fields. Audited as `create`.
pub async fn create_worker(store: &Store, actor: &Actor, input: NewWorker) -> Result<Worker> {
    actor.require(Permission::WorkersWrite)?;
    validate_new_worker(&input)?;
    let t = now();
    let w = Worker {
        id: new_id(),
        organization_id: actor.organization_id,
        legal_first_name: input.legal_first_name.trim().to_string(),
        legal_middle_name: trim_opt(input.legal_middle_name),
        legal_last_name: input.legal_last_name.trim().to_string(),
        preferred_name: trim_opt(input.preferred_name),
        email: trim_opt(input.email),
        phone: trim_opt(input.phone),
        address: input.address,
        custom_fields: input.custom_fields,
        worker_type: input.worker_type,
        status: input.status,
        legal_employer_id: input.legal_employer_id,
        home_location_id: input.home_location_id,
        department_id: input.department_id,
        manager_id: input.manager_id,
        flsa_status: input.flsa_status,
        contractor_entity: input.contractor_entity,
        business_name: trim_opt(input.business_name),
        start_date: input.start_date,
        end_date: input.end_date,
        tin_last4: None,
        created_at: t,
        updated_at: t,
    };
    validate_custom_fields(store, actor.organization_id, &w.custom_fields).await?;
    let mut tx = store.begin().await?;
    check_refs(
        &mut tx,
        actor.organization_id,
        w.legal_employer_id,
        w.home_location_id,
        w.department_id,
        w.manager_id,
    )
    .await?;
    insert_worker(&mut tx, &w).await?;
    audit::record(
        &mut tx,
        actor,
        "create",
        WORKER,
        w.id,
        None::<&()>,
        Some(&w),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(w)
}

/// Reads one worker. Allowed with `WorkersRead`, or for the worker themself.
pub async fn get_worker(store: &Store, actor: &Actor, id: Uuid) -> Result<Worker> {
    if !actor.is_self(id) {
        actor.require(Permission::WorkersRead)?;
    }
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    load_worker(&mut conn, actor.organization_id, id).await
}

/// Lists workers, sorted by last name. Filters are optional and combine with AND.
pub async fn list_workers(store: &Store, actor: &Actor, f: &WorkerFilter) -> Result<Vec<Worker>> {
    actor.require(Permission::WorkersRead)?;
    let status = f.status.map(WorkerStatus::as_str);
    let worker_type = f.worker_type.map(WorkerType::as_str);
    let pattern =
        f.q.as_deref()
            .map(str::trim)
            .filter(|q| !q.is_empty())
            .map(|q| format!("%{}%", escape_like(q)));
    let rows = sqlx::query_as::<_, WorkerRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {WORKER_COLS} FROM workers
         WHERE organization_id = ?
           AND (? IS NULL OR status = ?)
           AND (? IS NULL OR worker_type = ?)
           AND (? IS NULL OR home_location_id = ?)
           AND (? IS NULL OR legal_first_name LIKE ? ESCAPE '\\'
                          OR legal_last_name LIKE ? ESCAPE '\\'
                          OR preferred_name LIKE ? ESCAPE '\\'
                          OR email LIKE ? ESCAPE '\\')
         ORDER BY legal_last_name, legal_first_name, id"
    )))
    .bind(actor.organization_id)
    .bind(status)
    .bind(status)
    .bind(worker_type)
    .bind(worker_type)
    .bind(f.location_id)
    .bind(f.location_id)
    .bind(pattern.as_deref())
    .bind(pattern.as_deref())
    .bind(pattern.as_deref())
    .bind(pattern.as_deref())
    .bind(pattern.as_deref())
    .fetch_all(&store.pool)
    .await
    .map_err(db_err)?;
    rows.into_iter().map(Worker::try_from).collect()
}

/// Updates identity and contact fields. Allowed with `WorkersWrite`, or by the worker themself.
/// Employment fields cannot be changed here (the request type rejects them).
pub async fn update_worker_profile(
    store: &Store,
    actor: &Actor,
    id: Uuid,
    input: UpdateWorkerProfile,
) -> Result<Worker> {
    if !actor.is_self(id) {
        actor.require(Permission::WorkersWrite)?;
    }
    validate_update_worker_profile(&input)?;
    if let Some(values) = &input.custom_fields {
        validate_custom_fields(store, actor.organization_id, values).await?;
    }
    let mut tx = store.begin().await?;
    let before = load_worker(&mut tx, actor.organization_id, id).await?;
    let mut after = before.clone();
    if let Some(v) = input.legal_first_name {
        after.legal_first_name = v.trim().to_string();
    }
    if let Some(v) = input.legal_middle_name {
        after.legal_middle_name = trim_opt(v);
    }
    if let Some(v) = input.legal_last_name {
        after.legal_last_name = v.trim().to_string();
    }
    if let Some(v) = input.preferred_name {
        after.preferred_name = trim_opt(v);
    }
    if let Some(v) = input.email {
        after.email = trim_opt(v);
    }
    if let Some(v) = input.phone {
        after.phone = trim_opt(v);
    }
    if let Some(v) = input.address {
        after.address = v;
    }
    if let Some(v) = input.custom_fields {
        after.custom_fields = v;
    }
    after.updated_at = now();
    update_worker_row(&mut tx, &after).await?;
    audit::record(
        &mut tx,
        actor,
        "update",
        WORKER,
        id,
        Some(&before),
        Some(&after),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(after)
}

/// Computes the worker after `change` and runs every check, without writing. Returns `(before, after)`.
///
/// Personnel approval calls this too (WP-112), so a change that would fail on its effective date fails
/// at approval instead. The caller's transaction is used for the reads.
pub async fn preview_employment_change(
    tx: &mut Tx,
    actor: &Actor,
    worker_id: Uuid,
    change: &EmploymentChange,
) -> Result<(Worker, Worker)> {
    let before = load_worker(tx, actor.organization_id, worker_id).await?;
    let mut after = before.clone();
    if let Some(v) = change.worker_type {
        after.worker_type = v;
    }
    if let Some(v) = change.status {
        after.status = v;
    }
    if let Some(v) = change.legal_employer_id {
        after.legal_employer_id = v;
    }
    if let Some(v) = change.home_location_id {
        after.home_location_id = v;
    }
    if let Some(v) = change.department_id {
        after.department_id = v;
    }
    if let Some(v) = change.manager_id {
        after.manager_id = v;
    }
    if let Some(v) = change.flsa_status {
        after.flsa_status = v;
    }
    if let Some(v) = change.contractor_entity {
        after.contractor_entity = v;
    }
    if let Some(v) = change.business_name.clone() {
        after.business_name = v;
    }
    if let Some(v) = change.start_date {
        after.start_date = v;
    }
    if let Some(v) = change.end_date {
        after.end_date = v;
    }
    validate_employment(&after)?;
    check_refs(
        tx,
        actor.organization_id,
        after.legal_employer_id,
        after.home_location_id,
        after.department_id,
        after.manager_id,
    )
    .await?;
    Ok((before, after))
}

/// Applies an employment change to a worker inside the caller's transaction. Does **not** commit.
/// The caller checks permissions (personnel actions, WP-104). Audited as `employment_change`.
pub async fn apply_employment_change(
    tx: &mut Tx,
    actor: &Actor,
    worker_id: Uuid,
    change: EmploymentChange,
) -> Result<Worker> {
    let (before, mut after) = preview_employment_change(tx, actor, worker_id, &change).await?;
    after.updated_at = now();
    update_worker_row(tx, &after).await?;
    audit::record(
        tx,
        actor,
        "employment_change",
        WORKER,
        worker_id,
        Some(&before),
        Some(&after),
    )
    .await?;
    Ok(after)
}

// ---------- sensitive data ----------

/// Sensitive access: the permission, or the worker themself.
fn sensitive_access(actor: &Actor, id: Uuid, p: Permission) -> Result<()> {
    if actor.is_self(id) && actor.is_human() {
        Ok(())
    } else {
        actor.require(p)
    }
}

#[derive(sqlx::FromRow)]
struct SensitiveRow {
    tin_enc: Option<Vec<u8>>,
    tin_type: Option<String>,
    dob_enc: Option<Vec<u8>>,
    bank_routing_enc: Option<Vec<u8>>,
    bank_account_enc: Option<Vec<u8>>,
}

/// Decrypts the stored sensitive data. `None` when nothing has been stored yet.
async fn read_sensitive(
    conn: &mut SqliteConnection,
    crypto: &Crypto,
    org: Uuid,
    id: Uuid,
) -> Result<Option<SensitiveData>> {
    let Some(r) = sqlx::query_as::<_, SensitiveRow>(
        "SELECT tin_enc, tin_type, dob_enc, bank_routing_enc, bank_account_enc
         FROM worker_sensitive WHERE organization_id = ? AND worker_id = ?",
    )
    .bind(org)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)?
    else {
        return Ok(None);
    };
    let dec = |b: Option<Vec<u8>>| -> Result<Option<String>> {
        b.map(|b| crypto.decrypt_str(&b)).transpose()
    };
    Ok(Some(SensitiveData {
        tin: dec(r.tin_enc)?,
        tin_type: r
            .tin_type
            .as_deref()
            .map(|s| TinType::parse(s).ok_or_else(|| bad_value("tin_type", s)))
            .transpose()?,
        date_of_birth: dec(r.dob_enc)?
            .map(|s| NaiveDate::parse_from_str(&s, "%Y-%m-%d").map_err(Error::internal))
            .transpose()?,
        bank_routing: dec(r.bank_routing_enc)?,
        bank_account: dec(r.bank_account_enc)?,
    }))
}

/// The audit copy of sensitive data: enough to see that something changed, never the value.
#[derive(Serialize)]
struct MaskedSensitive {
    tin: Option<String>,
    tin_type: Option<TinType>,
    date_of_birth: Option<String>,
    bank_routing: Option<String>,
    bank_account: Option<String>,
}

fn last4(s: &str) -> String {
    let digits: Vec<char> = s.chars().filter(char::is_ascii_digit).collect();
    digits[digits.len().saturating_sub(4)..].iter().collect()
}

/// Keeps the dashes and the last four digits of a TIN: "123-45-6789" → "***-**-6789".
fn mask_tin(tin: &str) -> String {
    let total = tin.chars().filter(char::is_ascii_digit).count();
    let mut seen = 0;
    tin.chars()
        .map(|c| {
            if c.is_ascii_digit() {
                seen += 1;
                if seen > total.saturating_sub(4) {
                    c
                } else {
                    '*'
                }
            } else {
                c
            }
        })
        .collect()
}

fn mask(s: &SensitiveData) -> MaskedSensitive {
    MaskedSensitive {
        tin: s.tin.as_deref().map(mask_tin),
        tin_type: s.tin_type,
        date_of_birth: s.date_of_birth.map(|_| "****-**-**".to_string()),
        bank_routing: s
            .bank_routing
            .as_deref()
            .map(|r| format!("****{}", last4(r))),
        bank_account: s
            .bank_account
            .as_deref()
            .map(|a| format!("****{}", last4(a))),
    }
}

/// Reads sensitive data. Allowed with `SensitiveRead`, or for the worker themself.
/// Every read is audited as `view_sensitive` (no values in the log).
pub async fn get_sensitive(store: &Store, actor: &Actor, id: Uuid) -> Result<SensitiveData> {
    sensitive_access(actor, id, Permission::SensitiveRead)?;
    let mut tx = store.begin().await?;
    if !exists(&mut tx, "workers", actor.organization_id, id).await? {
        return Err(Error::NotFound(WORKER));
    }
    let data = read_sensitive(&mut tx, &store.crypto, actor.organization_id, id)
        .await?
        .unwrap_or_default();
    audit::record(
        &mut tx,
        actor,
        "view_sensitive",
        WORKER,
        id,
        None::<&()>,
        None::<&()>,
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(data)
}

/// Replaces the sensitive data (absent fields are cleared). Allowed with `SensitiveWrite`, or for the
/// worker themself. Updates `tin_last4` in the same transaction. Audited as `update_sensitive` with
/// masked before/after copies. Returns the updated worker.
pub async fn set_sensitive(
    store: &Store,
    actor: &Actor,
    id: Uuid,
    input: SensitiveData,
) -> Result<Worker> {
    sensitive_access(actor, id, Permission::SensitiveWrite)?;
    let t = now();
    validate_sensitive(&input, t.date_naive())?;
    let crypto = &store.crypto;
    let org = actor.organization_id;
    let tin_enc = input
        .tin
        .as_deref()
        .map(|v| crypto.encrypt_str(v))
        .transpose()?;
    let dob_enc = input
        .date_of_birth
        .map(|d| crypto.encrypt_str(&d.format("%Y-%m-%d").to_string()))
        .transpose()?;
    let routing_enc = input
        .bank_routing
        .as_deref()
        .map(|v| crypto.encrypt_str(v))
        .transpose()?;
    let account_enc = input
        .bank_account
        .as_deref()
        .map(|v| crypto.encrypt_str(v))
        .transpose()?;
    let tin_last4 = input.tin.as_deref().map(last4);

    let mut tx = store.begin().await?;
    let mut worker = load_worker(&mut tx, org, id).await?;
    let before = read_sensitive(&mut tx, crypto, org, id)
        .await?
        .map(|s| mask(&s));
    sqlx::query(
        "INSERT INTO worker_sensitive (worker_id, organization_id, tin_enc, tin_type, dob_enc,
             bank_routing_enc, bank_account_enc, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT (worker_id) DO UPDATE SET tin_enc = excluded.tin_enc, tin_type = excluded.tin_type,
             dob_enc = excluded.dob_enc, bank_routing_enc = excluded.bank_routing_enc,
             bank_account_enc = excluded.bank_account_enc, updated_at = excluded.updated_at",
    )
    .bind(id)
    .bind(org)
    .bind(tin_enc)
    .bind(input.tin_type.map(TinType::as_str))
    .bind(dob_enc)
    .bind(routing_enc)
    .bind(account_enc)
    .bind(t)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    sqlx::query(
        "UPDATE workers SET tin_last4 = ?, updated_at = ? WHERE organization_id = ? AND id = ?",
    )
    .bind(&tin_last4)
    .bind(t)
    .bind(org)
    .bind(id)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    let after = mask(&input);
    audit::record(
        &mut tx,
        actor,
        "update_sensitive",
        WORKER,
        id,
        before.as_ref(),
        Some(&after),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    worker.tin_last4 = tin_last4;
    worker.updated_at = t;
    Ok(worker)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audit::{AuditQuery, list as audit_list};
    use crate::organization::{create_legal_employer, create_work_location};
    use crate::testing::{actor_with, setup};
    use crate::users::{NewUser, authenticate, create_token, create_user};
    use hrms_core::auth::{AccessRole, ActorType};
    use hrms_core::organization::{LegalEmployer, NewLegalEmployer, NewWorkLocation};

    fn addr() -> Address {
        Address {
            line1: "1 Main St".into(),
            line2: None,
            city: "Orlando".into(),
            state: "FL".into(),
            postal_code: "32801".into(),
        }
    }

    async fn employer(store: &Store, owner: &Actor) -> LegalEmployer {
        create_legal_employer(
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
    }

    fn new_worker(legal_employer_id: Uuid, first: &str, last: &str) -> NewWorker {
        NewWorker {
            legal_first_name: first.into(),
            legal_middle_name: None,
            legal_last_name: last.into(),
            preferred_name: None,
            email: None,
            phone: None,
            address: None,
            custom_fields: Default::default(),
            worker_type: WorkerType::Employee,
            status: WorkerStatus::Candidate,
            legal_employer_id,
            home_location_id: None,
            department_id: None,
            manager_id: None,
            flsa_status: Some(FlsaStatus::NonExempt),
            contractor_entity: None,
            business_name: None,
            start_date: None,
            end_date: None,
        }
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

    /// Activates a candidate directly, as a hire would. Tests only: real hires go through personnel actions.
    async fn hire_in_place(store: &Store, owner: &Actor, id: Uuid) {
        let mut tx = store.begin().await.unwrap();
        apply_employment_change(
            &mut tx,
            owner,
            id,
            EmploymentChange {
                status: Some(WorkerStatus::Active),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }

    fn fields(r: Result<impl std::fmt::Debug>) -> Vec<String> {
        let Err(Error::Validation(errs)) = r else {
            panic!("expected validation error, got {r:?}")
        };
        errs.into_iter().map(|e| e.field).collect()
    }

    fn ssn_data() -> SensitiveData {
        SensitiveData {
            tin: Some("123-45-6789".into()),
            tin_type: Some(TinType::Ssn),
            date_of_birth: NaiveDate::from_ymd_opt(1990, 4, 12),
            bank_routing: Some("011000015".into()),
            bank_account: Some("123456789".into()),
        }
    }

    #[tokio::test]
    async fn create_get_with_audit() {
        let (store, owner) = setup().await;
        let e = employer(&store, &owner).await;
        let mut input = new_worker(e.id, "Ada", "Lovelace");
        input.email = Some(" ada@example.com ".into());
        let w = create_worker(&store, &owner, input).await.unwrap();
        assert_eq!(w.email.as_deref(), Some("ada@example.com"));
        assert_eq!(w.status, WorkerStatus::Candidate);
        assert_eq!(get_worker(&store, &owner, w.id).await.unwrap(), w);

        let log = audit_list(
            &store,
            &owner,
            &AuditQuery {
                entity_id: Some(w.id),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(log.len(), 1);
        assert_eq!(log[0].action, "create");
        assert_eq!(log[0].entity_type, "worker");
    }

    #[tokio::test]
    async fn list_filters_and_q_search() {
        let (store, owner) = setup().await;
        let e = employer(&store, &owner).await;
        let loc = create_work_location(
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

        let mut ada = new_worker(e.id, "Ada", "Lovelace");
        ada.home_location_id = Some(loc.id);
        ada.preferred_name = Some("Countess".into());
        let ada = create_worker(&store, &owner, ada).await.unwrap();
        hire_in_place(&store, &owner, ada.id).await;

        let mut grace = new_worker(e.id, "Grace", "Hopper");
        grace.worker_type = WorkerType::Contractor;
        grace.flsa_status = None;
        grace.contractor_entity = Some(ContractorEntity::Individual);
        let grace = create_worker(&store, &owner, grace).await.unwrap();
        hire_in_place(&store, &owner, grace.id).await;

        let mut alan = new_worker(e.id, "Alan", "Turing");
        alan.email = Some("alan@x.dev".into());
        create_worker(&store, &owner, alan).await.unwrap();

        let names = |ws: Vec<Worker>| -> Vec<String> {
            ws.into_iter().map(|w| w.legal_last_name).collect()
        };
        let all = WorkerFilter::default();
        assert_eq!(
            names(list_workers(&store, &owner, &all).await.unwrap()),
            ["Hopper", "Lovelace", "Turing"]
        );
        let active = WorkerFilter {
            status: Some(WorkerStatus::Active),
            ..Default::default()
        };
        assert_eq!(
            names(list_workers(&store, &owner, &active).await.unwrap()),
            ["Hopper", "Lovelace"]
        );
        let contractors = WorkerFilter {
            worker_type: Some(WorkerType::Contractor),
            ..Default::default()
        };
        assert_eq!(
            names(list_workers(&store, &owner, &contractors).await.unwrap()),
            ["Hopper"]
        );
        let at_hq = WorkerFilter {
            location_id: Some(loc.id),
            ..Default::default()
        };
        assert_eq!(
            names(list_workers(&store, &owner, &at_hq).await.unwrap()),
            ["Lovelace"]
        );
        let q = |s: &str| WorkerFilter {
            q: Some(s.into()),
            ..Default::default()
        };
        assert_eq!(
            names(list_workers(&store, &owner, &q("LOVE")).await.unwrap()),
            ["Lovelace"]
        );
        assert_eq!(
            names(list_workers(&store, &owner, &q("countess")).await.unwrap()),
            ["Lovelace"]
        );
        assert_eq!(
            names(list_workers(&store, &owner, &q("ALAN@X")).await.unwrap()),
            ["Turing"]
        );
        assert_eq!(
            names(list_workers(&store, &owner, &q("   ")).await.unwrap()).len(),
            3
        );
        // Wildcards in the query are literal, not patterns.
        assert!(
            list_workers(&store, &owner, &q("%"))
                .await
                .unwrap()
                .is_empty()
        );
        assert!(
            list_workers(&store, &owner, &q("_"))
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn workers_are_created_as_candidates_only() {
        let (store, owner) = setup().await;
        let e = employer(&store, &owner).await;
        let mut active = new_worker(e.id, "Ada", "Lovelace");
        active.status = WorkerStatus::Active;
        assert_eq!(
            fields(create_worker(&store, &owner, active).await),
            ["status"]
        );
        let mut terminated = new_worker(e.id, "Ada", "Lovelace");
        terminated.status = WorkerStatus::Terminated;
        terminated.end_date = Some(NaiveDate::from_ymd_opt(2026, 3, 1).unwrap());
        assert_eq!(
            fields(create_worker(&store, &owner, terminated).await),
            ["status", "end_date"]
        );
        // Nothing was written.
        assert!(
            list_workers(&store, &owner, &WorkerFilter::default())
                .await
                .unwrap()
                .is_empty()
        );
        // A candidate with a planned start date is fine.
        let w = create_worker(&store, &owner, new_worker(e.id, "Ada", "Lovelace"))
            .await
            .unwrap();
        assert_eq!(w.status, WorkerStatus::Candidate);
    }

    #[tokio::test]
    async fn duplicate_email_conflicts_case_insensitively() {
        let (store, owner) = setup().await;
        let e = employer(&store, &owner).await;
        let mut a = new_worker(e.id, "Ada", "Lovelace");
        a.email = Some("same@example.com".into());
        create_worker(&store, &owner, a).await.unwrap();
        let mut b = new_worker(e.id, "Grace", "Hopper");
        b.email = Some("SAME@example.com".into());
        assert!(matches!(
            create_worker(&store, &owner, b).await,
            Err(Error::Conflict(_))
        ));
    }

    #[tokio::test]
    async fn references_must_exist_in_organization() {
        let (store, owner) = setup().await;
        let e = employer(&store, &owner).await;

        let unknown_employer = new_worker(new_id(), "Ada", "Lovelace");
        assert_eq!(
            fields(create_worker(&store, &owner, unknown_employer).await),
            ["legal_employer_id"]
        );

        let mut unknown_manager = new_worker(e.id, "Ada", "Lovelace");
        unknown_manager.manager_id = Some(new_id());
        assert_eq!(
            fields(create_worker(&store, &owner, unknown_manager).await),
            ["manager_id"]
        );

        let mut unknown_location = new_worker(e.id, "Ada", "Lovelace");
        unknown_location.home_location_id = Some(new_id());
        assert_eq!(
            fields(create_worker(&store, &owner, unknown_location).await),
            ["home_location_id"]
        );

        let boss = create_worker(&store, &owner, new_worker(e.id, "Boss", "Person"))
            .await
            .unwrap();
        let mut report = new_worker(e.id, "Ada", "Lovelace");
        report.manager_id = Some(boss.id);
        let report = create_worker(&store, &owner, report).await.unwrap();
        assert_eq!(report.manager_id, Some(boss.id));
    }

    #[tokio::test]
    async fn profile_update_clears_and_conflicts() {
        let (store, owner) = setup().await;
        let e = employer(&store, &owner).await;
        let mut a = new_worker(e.id, "Ada", "Lovelace");
        a.phone = Some("555-0100".into());
        let a = create_worker(&store, &owner, a).await.unwrap();
        let mut b = new_worker(e.id, "Grace", "Hopper");
        b.email = Some("grace@example.com".into());
        create_worker(&store, &owner, b).await.unwrap();

        let u = update_worker_profile(
            &store,
            &owner,
            a.id,
            UpdateWorkerProfile {
                phone: Some(None),
                preferred_name: Some(Some("Countess".into())),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(u.phone, None);
        assert_eq!(u.preferred_name.as_deref(), Some("Countess"));
        assert_eq!(u.legal_last_name, "Lovelace");
        assert_eq!(get_worker(&store, &owner, a.id).await.unwrap(), u);

        let clash = UpdateWorkerProfile {
            email: Some(Some("GRACE@example.com".into())),
            ..Default::default()
        };
        assert!(matches!(
            update_worker_profile(&store, &owner, a.id, clash).await,
            Err(Error::Conflict(_))
        ));
    }

    #[tokio::test]
    async fn sensitive_round_trip_and_audit_has_no_plaintext() {
        let (store, owner) = setup().await;
        let e = employer(&store, &owner).await;
        let w = create_worker(&store, &owner, new_worker(e.id, "Ada", "Lovelace"))
            .await
            .unwrap();
        assert_eq!(
            get_sensitive(&store, &owner, w.id).await.unwrap(),
            SensitiveData::default()
        );

        let saved = set_sensitive(&store, &owner, w.id, ssn_data())
            .await
            .unwrap();
        assert_eq!(saved.tin_last4.as_deref(), Some("6789"));
        assert_eq!(
            get_sensitive(&store, &owner, w.id).await.unwrap(),
            ssn_data()
        );

        // Replacement clears what is absent.
        let cleared = set_sensitive(&store, &owner, w.id, SensitiveData::default())
            .await
            .unwrap();
        assert_eq!(cleared.tin_last4, None);
        assert_eq!(
            get_sensitive(&store, &owner, w.id).await.unwrap(),
            SensitiveData::default()
        );
        set_sensitive(&store, &owner, w.id, ssn_data())
            .await
            .unwrap();

        let log = audit_list(
            &store,
            &owner,
            &AuditQuery {
                entity_id: Some(w.id),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let actions: Vec<&str> = log.iter().map(|l| l.action.as_str()).collect();
        assert!(actions.contains(&"update_sensitive"));
        assert!(actions.contains(&"view_sensitive"));
        let views: Vec<_> = log
            .iter()
            .filter(|l| l.action == "view_sensitive")
            .collect();
        assert!(
            views
                .iter()
                .all(|l| l.before_json.is_none() && l.after_json.is_none())
        );

        let json: String = log
            .iter()
            .flat_map(|l| [l.before_json.clone(), l.after_json.clone()])
            .flatten()
            .collect::<Vec<_>>()
            .join("\n");
        assert!(json.contains("6789"), "masked copy should keep last four");
        for secret in ["123-45", "123456789", "011000015", "1990-04-12"] {
            assert!(!json.contains(secret), "audit leaked {secret}: {json}");
        }
    }

    #[tokio::test]
    async fn permissions_for_roles() {
        let (store, owner) = setup().await;
        let e = employer(&store, &owner).await;
        let w = create_worker(&store, &owner, new_worker(e.id, "Ada", "Lovelace"))
            .await
            .unwrap();
        let manager = actor_with(&store, &owner, &[AccessRole::Manager]).await;
        let payroll = actor_with(&store, &owner, &[AccessRole::PayrollAdmin]).await;

        assert!(matches!(
            create_worker(&store, &manager, new_worker(e.id, "X", "Y")).await,
            Err(Error::Forbidden(_))
        ));
        assert_eq!(
            list_workers(&store, &manager, &WorkerFilter::default())
                .await
                .unwrap()
                .len(),
            1
        );
        assert!(matches!(
            get_sensitive(&store, &manager, w.id).await,
            Err(Error::Forbidden(_))
        ));
        assert!(matches!(
            set_sensitive(&store, &manager, w.id, ssn_data()).await,
            Err(Error::Forbidden(_))
        ));
        // Payroll holds both WorkersRead and SensitiveRead/Write per the permission table.
        assert!(get_worker(&store, &payroll, w.id).await.is_ok());
        assert!(get_sensitive(&store, &payroll, w.id).await.is_ok());
        // An employee who is not this worker holds neither.
        let stranger = actor_with(&store, &owner, &[AccessRole::Employee]).await;
        assert!(matches!(
            get_worker(&store, &stranger, w.id).await,
            Err(Error::Forbidden(_))
        ));
        assert!(matches!(
            get_sensitive(&store, &stranger, w.id).await,
            Err(Error::Forbidden(_))
        ));
    }

    #[tokio::test]
    async fn employee_reads_and_edits_self_only() {
        let (store, owner) = setup().await;
        let e = employer(&store, &owner).await;
        let me = create_worker(&store, &owner, new_worker(e.id, "Ada", "Lovelace"))
            .await
            .unwrap();
        let other = create_worker(&store, &owner, new_worker(e.id, "Grace", "Hopper"))
            .await
            .unwrap();
        let emp = worker_actor(&store, &owner, me.id, &[AccessRole::Employee]).await;

        assert_eq!(get_worker(&store, &emp, me.id).await.unwrap(), me);
        assert!(matches!(
            get_worker(&store, &emp, other.id).await,
            Err(Error::Forbidden(_))
        ));
        assert!(matches!(
            list_workers(&store, &emp, &WorkerFilter::default()).await,
            Err(Error::Forbidden(_))
        ));

        let edited = update_worker_profile(
            &store,
            &emp,
            me.id,
            UpdateWorkerProfile {
                phone: Some(Some("555-0199".into())),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(edited.phone.as_deref(), Some("555-0199"));
        assert!(matches!(
            update_worker_profile(&store, &emp, other.id, UpdateWorkerProfile::default()).await,
            Err(Error::Forbidden(_))
        ));

        set_sensitive(&store, &emp, me.id, ssn_data())
            .await
            .unwrap();
        assert_eq!(
            get_sensitive(&store, &emp, me.id).await.unwrap(),
            ssn_data()
        );
        assert!(matches!(
            get_sensitive(&store, &emp, other.id).await,
            Err(Error::Forbidden(_))
        ));
        assert!(matches!(
            set_sensitive(&store, &emp, other.id, ssn_data()).await,
            Err(Error::Forbidden(_))
        ));
    }

    #[tokio::test]
    async fn other_organizations_are_invisible() {
        let (store, owner) = setup().await;
        let e = employer(&store, &owner).await;
        let w = create_worker(&store, &owner, new_worker(e.id, "Ada", "Lovelace"))
            .await
            .unwrap();
        set_sensitive(&store, &owner, w.id, ssn_data())
            .await
            .unwrap();
        let other = Actor {
            organization_id: new_id(),
            ..owner.clone()
        };
        assert!(matches!(
            get_worker(&store, &other, w.id).await,
            Err(Error::NotFound(_))
        ));
        assert!(matches!(
            get_sensitive(&store, &other, w.id).await,
            Err(Error::NotFound(_))
        ));
        assert!(
            list_workers(&store, &other, &WorkerFilter::default())
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn employment_change_switches_employee_to_contractor() {
        let (store, owner) = setup().await;
        let e = employer(&store, &owner).await;
        let w = create_worker(&store, &owner, new_worker(e.id, "Ada", "Lovelace"))
            .await
            .unwrap();
        let switch = |clear_flsa: bool| EmploymentChange {
            worker_type: Some(WorkerType::Contractor),
            contractor_entity: Some(Some(ContractorEntity::Individual)),
            flsa_status: if clear_flsa { Some(None) } else { None },
            ..Default::default()
        };

        // Without clearing flsa_status the record is invalid, and the rollback leaves nothing behind.
        let mut tx = store.begin().await.unwrap();
        assert_eq!(
            fields(apply_employment_change(&mut tx, &owner, w.id, switch(false)).await),
            ["flsa_status"]
        );
        tx.rollback().await.unwrap();

        // A valid change is visible only after the caller commits.
        let mut tx = store.begin().await.unwrap();
        let changed = apply_employment_change(&mut tx, &owner, w.id, switch(true))
            .await
            .unwrap();
        assert_eq!(changed.worker_type, WorkerType::Contractor);
        assert_eq!(changed.flsa_status, None);
        tx.rollback().await.unwrap();
        assert_eq!(
            get_worker(&store, &owner, w.id).await.unwrap().worker_type,
            WorkerType::Employee
        );

        let mut tx = store.begin().await.unwrap();
        apply_employment_change(&mut tx, &owner, w.id, switch(true))
            .await
            .unwrap();
        tx.commit().await.unwrap();
        let stored = get_worker(&store, &owner, w.id).await.unwrap();
        assert_eq!(stored.worker_type, WorkerType::Contractor);
        assert_eq!(stored.flsa_status, None);

        let log = audit_list(
            &store,
            &owner,
            &AuditQuery {
                entity_id: Some(w.id),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert!(log.iter().any(|l| l.action == "employment_change"));
    }

    #[tokio::test]
    async fn employment_change_checks_references_and_self_manager() {
        let (store, owner) = setup().await;
        let e = employer(&store, &owner).await;
        let w = create_worker(&store, &owner, new_worker(e.id, "Ada", "Lovelace"))
            .await
            .unwrap();
        let mut tx = store.begin().await.unwrap();
        let self_manager = EmploymentChange {
            manager_id: Some(Some(w.id)),
            ..Default::default()
        };
        assert_eq!(
            fields(apply_employment_change(&mut tx, &owner, w.id, self_manager).await),
            ["manager_id"]
        );
        let bad_employer = EmploymentChange {
            legal_employer_id: Some(new_id()),
            ..Default::default()
        };
        assert_eq!(
            fields(apply_employment_change(&mut tx, &owner, w.id, bad_employer).await),
            ["legal_employer_id"]
        );
        tx.rollback().await.unwrap();
    }

    #[tokio::test]
    async fn department_and_custom_fields_are_checked() {
        use hrms_core::custom_fields::{CustomEntity, FieldType, NewCustomFieldDef};
        let (store, owner) = setup().await;
        let e = employer(&store, &owner).await;
        let mut input = new_worker(e.id, "Ana", "Lopez");
        input.department_id = Some(new_id());
        let Err(Error::Validation(errs)) = create_worker(&store, &owner, input.clone()).await
        else {
            panic!("unknown department must be rejected")
        };
        assert_eq!(errs[0].field, "department_id");

        crate::custom_fields::create_custom_field(
            &store,
            &owner,
            NewCustomFieldDef {
                entity: CustomEntity::Worker,
                key: "shirt_size".into(),
                label: "Shirt size".into(),
                field_type: FieldType::Select,
                options: Some(vec!["S".into(), "M".into()]),
                required: Some(true),
                help_text: None,
                position: None,
            },
        )
        .await
        .unwrap();
        input.department_id = None;
        let Err(Error::Validation(errs)) = create_worker(&store, &owner, input.clone()).await
        else {
            panic!("missing required custom field must be rejected")
        };
        assert_eq!(errs[0].field, "custom_fields.shirt_size");
        input
            .custom_fields
            .insert("shirt_size".into(), serde_json::json!("M"));
        create_worker(&store, &owner, input).await.unwrap();
    }
}
