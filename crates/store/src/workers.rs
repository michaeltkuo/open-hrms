//! Worker services (WP-103): the person record, encrypted sensitive data, and the employment-change
//! entry point used by personnel actions (WP-104). Follows the shape of `organization.rs`.
use chrono::{DateTime, NaiveDate, Utc};
use hrms_core::auth::{Actor, Permission};
use hrms_core::custom_fields::{CustomEntity, CustomFieldDef, FieldType};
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
use crate::db::{Page, Tx, db_err, now};
use crate::scopes;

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

/// The `active` flag of a row in `table` (a constant with an `active` column), or `None` if it does not exist.
async fn active_flag(
    conn: &mut SqliteConnection,
    table: &str,
    org: Uuid,
    id: Uuid,
) -> Result<Option<bool>> {
    sqlx::query_scalar::<_, bool>(sqlx::AssertSqlSafe(format!(
        "SELECT active FROM {table} WHERE organization_id = ? AND id = ?"
    )))
    .bind(org)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)
}

/// A work location's legal employer and `active` flag, or `None` if it does not exist.
async fn location_employer_and_active(
    conn: &mut SqliteConnection,
    org: Uuid,
    id: Uuid,
) -> Result<Option<(Uuid, bool)>> {
    sqlx::query_as::<_, (Uuid, bool)>(
        "SELECT legal_employer_id, active FROM work_locations WHERE organization_id = ? AND id = ?",
    )
    .bind(org)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)
}

/// A worker's status and manager, or `None` if the worker does not exist.
async fn worker_status_and_manager(
    conn: &mut SqliteConnection,
    org: Uuid,
    id: Uuid,
) -> Result<Option<(String, Option<Uuid>)>> {
    sqlx::query_as::<_, (String, Option<Uuid>)>(
        "SELECT status, manager_id FROM workers WHERE organization_id = ? AND id = ?",
    )
    .bind(org)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)
}

/// True when following `manager_id` upward from `start` reaches `target` (WP-113). Gives up after
/// 100 steps, so corrupt data cannot loop forever.
async fn reaches_upward(
    conn: &mut SqliteConnection,
    org: Uuid,
    start: Uuid,
    target: Uuid,
) -> Result<bool> {
    let mut current = Some(start);
    for _ in 0..100 {
        let Some(node) = current else {
            return Ok(false);
        };
        if node == target {
            return Ok(true);
        }
        current = worker_status_and_manager(&mut *conn, org, node)
            .await?
            .and_then(|(_, manager)| manager);
    }
    Ok(false)
}

/// Checks the references of a worker record (WP-113). Each problem is one field error on that field:
///
/// - the legal employer, home location and department exist and are active; the home location belongs
///   to the worker's legal employer;
/// - the manager exists, is not terminated, and (for an existing worker, `worker_id` set) following the
///   manager chain upward never reaches the worker.
///
/// `worker_id` is `None` on create.
async fn check_refs(
    conn: &mut SqliteConnection,
    org: Uuid,
    worker_id: Option<Uuid>,
    legal_employer_id: Uuid,
    home_location_id: Option<Uuid>,
    department_id: Option<Uuid>,
    manager_id: Option<Uuid>,
) -> Result<()> {
    let mut errs = Vec::new();
    match active_flag(&mut *conn, "legal_employers", org, legal_employer_id).await? {
        None => errs.push(FieldError::new("legal_employer_id", "does not exist")),
        Some(false) => errs.push(FieldError::new("legal_employer_id", "is inactive")),
        Some(true) => {}
    }
    if let Some(id) = home_location_id {
        match location_employer_and_active(&mut *conn, org, id).await? {
            None => errs.push(FieldError::new("home_location_id", "does not exist")),
            Some((employer, active)) => {
                if !active {
                    errs.push(FieldError::new("home_location_id", "is inactive"));
                }
                if employer != legal_employer_id {
                    errs.push(FieldError::new(
                        "home_location_id",
                        "belongs to another legal employer",
                    ));
                }
            }
        }
    }
    if let Some(id) = department_id {
        match active_flag(&mut *conn, "departments", org, id).await? {
            None => errs.push(FieldError::new("department_id", "does not exist")),
            Some(false) => errs.push(FieldError::new("department_id", "is inactive")),
            Some(true) => {}
        }
    }
    if let Some(id) = manager_id {
        match worker_status_and_manager(&mut *conn, org, id).await? {
            None => errs.push(FieldError::new("manager_id", "does not exist")),
            Some((status, _)) => {
                if status == WorkerStatus::Terminated.as_str() {
                    errs.push(FieldError::new("manager_id", "is terminated"));
                }
                if let Some(me) = worker_id
                    && reaches_upward(&mut *conn, org, id, me).await?
                {
                    errs.push(FieldError::new(
                        "manager_id",
                        "would create a reporting cycle",
                    ));
                }
            }
        }
    }
    if errs.is_empty() {
        Ok(())
    } else {
        Err(Error::Validation(errs))
    }
}

/// Checks custom field values for create against the organization's active worker field definitions
/// (WP-105). Runs before the transaction opens: it reads through the pool.
async fn validate_custom_fields(
    store: &Store,
    org: Uuid,
    values: &serde_json::Map<String, serde_json::Value>,
) -> Result<()> {
    let defs = crate::custom_fields::active_defs_for(store, org, CustomEntity::Worker).await?;
    hrms_core::custom_fields::validate_values(&defs, values)
}

/// Every worker field definition, active or inactive (WP-113), for PATCH. Loads only the columns the
/// validator reads; the other fields of `CustomFieldDef` are placeholders that no check looks at.
async fn all_worker_defs(conn: &mut SqliteConnection, org: Uuid) -> Result<Vec<CustomFieldDef>> {
    #[derive(sqlx::FromRow)]
    struct DefCore {
        field_key: String,
        field_type: String,
        options: String,
        required: bool,
        active: bool,
    }
    let rows = sqlx::query_as::<_, DefCore>(
        "SELECT field_key, field_type, options, required, active FROM custom_field_defs
         WHERE organization_id = ? AND entity = ? ORDER BY position, id",
    )
    .bind(org)
    .bind(CustomEntity::Worker.as_str())
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;
    let t = now();
    rows.into_iter()
        .map(|r| {
            Ok(CustomFieldDef {
                id: Uuid::nil(),
                organization_id: org,
                entity: CustomEntity::Worker,
                key: r.field_key,
                label: String::new(),
                field_type: FieldType::parse(&r.field_type)
                    .ok_or_else(|| Error::internal("unknown field_type in custom_field_defs"))?,
                options: serde_json::from_str(&r.options).map_err(Error::internal)?,
                required: r.required,
                help_text: None,
                position: 0,
                active: r.active,
                created_at: t,
                updated_at: t,
            })
        })
        .collect()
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
    validate_custom_fields(store, actor.organization_id, &input.custom_fields).await?;
    let mut tx = store.begin().await?;
    let w = create_worker_in_tx(&mut tx, actor, input).await?;
    tx.commit().await.map_err(db_err)?;
    Ok(w)
}

/// Same as `create_worker`, inside the caller's transaction (offers, WP-210). Checks the same
/// rules and writes the same audit entry. Custom field values are NOT validated here (that reads
/// the pool, which an open transaction would deadlock on): validate them before opening the
/// transaction, or pass none.
pub async fn create_worker_in_tx(tx: &mut Tx, actor: &Actor, input: NewWorker) -> Result<Worker> {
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
    check_refs(
        tx,
        actor.organization_id,
        None,
        w.legal_employer_id,
        w.home_location_id,
        w.department_id,
        w.manager_id,
    )
    .await?;
    insert_worker(tx, &w).await?;
    audit::record(tx, actor, "create", WORKER, w.id, None::<&()>, Some(&w)).await?;
    Ok(w)
}

/// Reads one worker. Allowed with `WorkersRead`, or for the worker themself.
pub async fn get_worker(store: &Store, actor: &Actor, id: Uuid) -> Result<Worker> {
    if !actor.is_self(id) {
        actor.require(Permission::WorkersRead)?;
    }
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    scopes::require_in_scope(&mut conn, actor, id).await?;
    load_worker(&mut conn, actor.organization_id, id).await
}

/// The WHERE clause of `list_workers`. Its binds, in order: org, then each optional filter's
/// pair (status, worker type, location, then the search pattern four times).
const WORKER_FILTER: &str = "organization_id = ?
           AND (? IS NULL OR status = ?)
           AND (? IS NULL OR worker_type = ?)
           AND (? IS NULL OR home_location_id = ?)
           AND (? IS NULL OR legal_first_name LIKE ? ESCAPE '\\'
                          OR legal_last_name LIKE ? ESCAPE '\\'
                          OR preferred_name LIKE ? ESCAPE '\\'
                          OR email LIKE ? ESCAPE '\\')";

/// Lists workers, sorted by last name. Filters are optional and combine with AND. Returns one page
/// and the total number of matching workers (before paging).
pub async fn list_workers(
    store: &Store,
    actor: &Actor,
    f: &WorkerFilter,
    page: Page,
) -> Result<(Vec<Worker>, i64)> {
    actor.require(Permission::WorkersRead)?;
    let scope = {
        let mut conn = store.pool.acquire().await.map_err(db_err)?;
        scopes::with_self(scopes::worker_scope(&mut conn, actor).await?, actor)
    };
    let (scope_sql, scope_ids) = scopes::scope_clause("id", &scope);
    let status = f.status.map(WorkerStatus::as_str);
    let worker_type = f.worker_type.map(WorkerType::as_str);
    let pattern =
        f.q.as_deref()
            .map(str::trim)
            .filter(|q| !q.is_empty())
            .map(|q| format!("%{}%", escape_like(q)));
    let mut count_q = sqlx::query_scalar::<_, i64>(sqlx::AssertSqlSafe(format!(
        "SELECT COUNT(*) FROM workers WHERE {WORKER_FILTER}{scope_sql}"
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
    .bind(pattern.as_deref());
    for id in &scope_ids {
        count_q = count_q.bind(*id);
    }
    let total: i64 = count_q.fetch_one(&store.pool).await.map_err(db_err)?;
    let mut rows_q = sqlx::query_as::<_, WorkerRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {WORKER_COLS} FROM workers WHERE {WORKER_FILTER}{scope_sql}
         ORDER BY legal_last_name, legal_first_name, id
         LIMIT ? OFFSET ?"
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
    .bind(pattern.as_deref());
    for id in &scope_ids {
        rows_q = rows_q.bind(*id);
    }
    let rows = rows_q
        .bind(page.limit)
        .bind(page.offset)
        .fetch_all(&store.pool)
        .await
        .map_err(db_err)?;
    let workers = rows
        .into_iter()
        .map(Worker::try_from)
        .collect::<Result<Vec<_>>>()?;
    Ok((workers, total))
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
    if let Some(patch) = input.custom_fields {
        // Every definition counts here, so a stored value of an inactive field is kept, not rejected (WP-113).
        let defs = all_worker_defs(&mut tx, actor.organization_id).await?;
        hrms_core::custom_fields::validate_patch(&defs, &before.custom_fields, &patch)?;
        after.custom_fields = hrms_core::custom_fields::merge_values(&before.custom_fields, &patch);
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
        Some(worker_id),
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

/// Patches the sensitive data (WP-113): absent fields keep their stored value, `null` clears a field.
/// Allowed with `SensitiveWrite`, or for the worker themself. The merged result is validated, then
/// written. Updates `tin_last4` in the same transaction. Audited as `update_sensitive` with masked
/// before/after copies. Returns the updated worker.
pub async fn set_sensitive(
    store: &Store,
    actor: &Actor,
    id: Uuid,
    patch: SensitivePatch,
) -> Result<Worker> {
    sensitive_access(actor, id, Permission::SensitiveWrite)?;
    let t = now();
    let crypto = &store.crypto;
    let org = actor.organization_id;
    let mut tx = store.begin().await?;
    let mut worker = load_worker(&mut tx, org, id).await?;
    let stored = read_sensitive(&mut tx, crypto, org, id).await?;
    let before = stored.as_ref().map(mask);
    let input = patch.apply(stored.unwrap_or_default());
    validate_sensitive(&input, t.date_naive())?;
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
    use crate::db::Page;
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

    /// The same data as `ssn_data`, as a patch that sets every field.
    fn ssn_patch() -> SensitivePatch {
        let d = ssn_data();
        SensitivePatch {
            tin: Some(d.tin),
            tin_type: Some(d.tin_type),
            date_of_birth: Some(d.date_of_birth),
            bank_routing: Some(d.bank_routing),
            bank_account: Some(d.bank_account),
        }
    }

    /// A patch that clears every field.
    fn clear_all_patch() -> SensitivePatch {
        SensitivePatch {
            tin: Some(None),
            tin_type: Some(None),
            date_of_birth: Some(None),
            bank_routing: Some(None),
            bank_account: Some(None),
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
            names(
                list_workers(
                    &store,
                    &owner,
                    &all,
                    Page {
                        limit: 1000,
                        offset: 0
                    }
                )
                .await
                .unwrap()
                .0
            ),
            ["Hopper", "Lovelace", "Turing"]
        );
        let active = WorkerFilter {
            status: Some(WorkerStatus::Active),
            ..Default::default()
        };
        assert_eq!(
            names(
                list_workers(
                    &store,
                    &owner,
                    &active,
                    Page {
                        limit: 1000,
                        offset: 0
                    }
                )
                .await
                .unwrap()
                .0
            ),
            ["Hopper", "Lovelace"]
        );
        let contractors = WorkerFilter {
            worker_type: Some(WorkerType::Contractor),
            ..Default::default()
        };
        assert_eq!(
            names(
                list_workers(
                    &store,
                    &owner,
                    &contractors,
                    Page {
                        limit: 1000,
                        offset: 0
                    }
                )
                .await
                .unwrap()
                .0
            ),
            ["Hopper"]
        );
        let at_hq = WorkerFilter {
            location_id: Some(loc.id),
            ..Default::default()
        };
        assert_eq!(
            names(
                list_workers(
                    &store,
                    &owner,
                    &at_hq,
                    Page {
                        limit: 1000,
                        offset: 0
                    }
                )
                .await
                .unwrap()
                .0
            ),
            ["Lovelace"]
        );
        let q = |s: &str| WorkerFilter {
            q: Some(s.into()),
            ..Default::default()
        };
        assert_eq!(
            names(
                list_workers(
                    &store,
                    &owner,
                    &q("LOVE"),
                    Page {
                        limit: 1000,
                        offset: 0
                    }
                )
                .await
                .unwrap()
                .0
            ),
            ["Lovelace"]
        );
        assert_eq!(
            names(
                list_workers(
                    &store,
                    &owner,
                    &q("countess"),
                    Page {
                        limit: 1000,
                        offset: 0
                    }
                )
                .await
                .unwrap()
                .0
            ),
            ["Lovelace"]
        );
        assert_eq!(
            names(
                list_workers(
                    &store,
                    &owner,
                    &q("ALAN@X"),
                    Page {
                        limit: 1000,
                        offset: 0
                    }
                )
                .await
                .unwrap()
                .0
            ),
            ["Turing"]
        );
        assert_eq!(
            names(
                list_workers(
                    &store,
                    &owner,
                    &q("   "),
                    Page {
                        limit: 1000,
                        offset: 0
                    }
                )
                .await
                .unwrap()
                .0
            )
            .len(),
            3
        );
        // Wildcards in the query are literal, not patterns.
        assert!(
            list_workers(
                &store,
                &owner,
                &q("%"),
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
        assert!(
            list_workers(
                &store,
                &owner,
                &q("_"),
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
            list_workers(
                &store,
                &owner,
                &WorkerFilter::default(),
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

        let saved = set_sensitive(&store, &owner, w.id, ssn_patch())
            .await
            .unwrap();
        assert_eq!(saved.tin_last4.as_deref(), Some("6789"));
        assert_eq!(
            get_sensitive(&store, &owner, w.id).await.unwrap(),
            ssn_data()
        );

        // A null for each field clears it.
        let cleared = set_sensitive(&store, &owner, w.id, clear_all_patch())
            .await
            .unwrap();
        assert_eq!(cleared.tin_last4, None);
        assert_eq!(
            get_sensitive(&store, &owner, w.id).await.unwrap(),
            SensitiveData::default()
        );
        set_sensitive(&store, &owner, w.id, ssn_patch())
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
        // Scoped to the employer, so the manager sees the employer's workers.
        crate::scopes::add_user_scope(
            &store,
            &owner,
            manager.user_id,
            hrms_core::scopes::NewUserScope {
                kind: hrms_core::scopes::ScopeKind::LegalEmployer,
                ref_id: e.id,
            },
        )
        .await
        .unwrap();
        let payroll = actor_with(&store, &owner, &[AccessRole::PayrollAdmin]).await;

        assert!(matches!(
            create_worker(&store, &manager, new_worker(e.id, "X", "Y")).await,
            Err(Error::Forbidden(_))
        ));
        assert_eq!(
            list_workers(
                &store,
                &manager,
                &WorkerFilter::default(),
                Page {
                    limit: 1000,
                    offset: 0
                }
            )
            .await
            .unwrap()
            .0
            .len(),
            1
        );
        assert!(matches!(
            get_sensitive(&store, &manager, w.id).await,
            Err(Error::Forbidden(_))
        ));
        assert!(matches!(
            set_sensitive(&store, &manager, w.id, ssn_patch()).await,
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
            list_workers(
                &store,
                &emp,
                &WorkerFilter::default(),
                Page {
                    limit: 1000,
                    offset: 0
                }
            )
            .await,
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

        set_sensitive(&store, &emp, me.id, ssn_patch())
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
            set_sensitive(&store, &emp, other.id, ssn_patch()).await,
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
        set_sensitive(&store, &owner, w.id, ssn_patch())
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
            list_workers(
                &store,
                &other,
                &WorkerFilter::default(),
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
    #[tokio::test]
    async fn sensitive_patch_keeps_absent_fields() {
        let (store, owner) = setup().await;
        let e = employer(&store, &owner).await;
        let w = create_worker(&store, &owner, new_worker(e.id, "Ada", "Lovelace"))
            .await
            .unwrap();
        set_sensitive(&store, &owner, w.id, ssn_patch())
            .await
            .unwrap();

        // Bank fields only: the TIN and the date of birth stay.
        let bank = SensitivePatch {
            bank_routing: Some(Some("011000015".into())),
            bank_account: Some(Some("9876543210".into())),
            ..Default::default()
        };
        let saved = set_sensitive(&store, &owner, w.id, bank).await.unwrap();
        assert_eq!(saved.tin_last4.as_deref(), Some("6789"));
        let data = get_sensitive(&store, &owner, w.id).await.unwrap();
        assert_eq!(data.tin.as_deref(), Some("123-45-6789"));
        assert_eq!(data.tin_type, Some(TinType::Ssn));
        assert_eq!(data.date_of_birth, NaiveDate::from_ymd_opt(1990, 4, 12));
        assert_eq!(data.bank_account.as_deref(), Some("9876543210"));

        // Clearing only the routing number leaves an account without one: rejected, nothing written.
        let half = SensitivePatch {
            bank_routing: Some(None),
            ..Default::default()
        };
        assert_eq!(
            fields(set_sensitive(&store, &owner, w.id, half).await),
            ["bank_routing"]
        );
        assert_eq!(
            get_sensitive(&store, &owner, w.id)
                .await
                .unwrap()
                .bank_routing
                .as_deref(),
            Some("011000015")
        );

        // A TIN type with no TIN on a worker that has none is rejected.
        let bare = create_worker(&store, &owner, new_worker(e.id, "Grace", "Hopper"))
            .await
            .unwrap();
        let type_only = SensitivePatch {
            tin_type: Some(Some(TinType::Ssn)),
            ..Default::default()
        };
        assert_eq!(
            fields(set_sensitive(&store, &owner, bare.id, type_only).await),
            ["tin_type"]
        );
    }

    #[tokio::test]
    async fn references_must_be_active_and_matching() {
        use crate::departments::{create_department, update_department};
        use hrms_core::departments::{NewDepartment, UpdateDepartment};
        let (store, owner) = setup().await;
        let e = employer(&store, &owner).await;
        let other = create_legal_employer(
            &store,
            &owner,
            NewLegalEmployer {
                name: "Other LLC".into(),
                ein: None,
                address: addr(),
            },
        )
        .await
        .unwrap();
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
        let dept = create_department(
            &store,
            &owner,
            NewDepartment {
                name: "Ops".into(),
                code: None,
                parent_id: None,
            },
        )
        .await
        .unwrap();
        let mut ada_input = new_worker(e.id, "Ada", "Lovelace");
        ada_input.home_location_id = Some(loc.id);
        ada_input.department_id = Some(dept.id);
        let ada = create_worker(&store, &owner, ada_input).await.unwrap();

        // A legal employer change that leaves a location of another employer.
        let mut tx = store.begin().await.unwrap();
        let switch = EmploymentChange {
            legal_employer_id: Some(other.id),
            ..Default::default()
        };
        assert_eq!(
            fields(apply_employment_change(&mut tx, &owner, ada.id, switch).await),
            ["home_location_id"]
        );
        tx.rollback().await.unwrap();

        // Inactive department and inactive location.
        update_department(
            &store,
            &owner,
            dept.id,
            UpdateDepartment {
                active: Some(false),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let annex = create_work_location(
            &store,
            &owner,
            NewWorkLocation {
                legal_employer_id: e.id,
                name: "Annex".into(),
                address: addr(),
                time_zone: "America/New_York".into(),
            },
        )
        .await
        .unwrap();
        crate::organization::update_work_location(
            &store,
            &owner,
            annex.id,
            hrms_core::organization::UpdateWorkLocation {
                active: Some(false),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let mut tx = store.begin().await.unwrap();
        let transfer = EmploymentChange {
            home_location_id: Some(Some(annex.id)),
            department_id: Some(Some(dept.id)),
            ..Default::default()
        };
        assert_eq!(
            fields(apply_employment_change(&mut tx, &owner, ada.id, transfer).await),
            ["home_location_id", "department_id"]
        );
        tx.rollback().await.unwrap();

        // Creating under an inactive employer fails.
        update_legal_employer_active(&store, &owner, other.id, false).await;
        let mut lost = new_worker(other.id, "Lost", "Soul");
        lost.flsa_status = Some(FlsaStatus::NonExempt);
        assert_eq!(
            fields(create_worker(&store, &owner, lost).await),
            ["legal_employer_id"]
        );
    }

    /// Sets a legal employer's `active` flag, for tests.
    async fn update_legal_employer_active(store: &Store, owner: &Actor, id: Uuid, active: bool) {
        crate::organization::update_legal_employer(
            store,
            owner,
            id,
            hrms_core::organization::UpdateLegalEmployer {
                active: Some(active),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn manager_must_be_live_and_not_create_a_cycle() {
        let (store, owner) = setup().await;
        let e = employer(&store, &owner).await;
        let boss = create_worker(&store, &owner, new_worker(e.id, "Boss", "Person"))
            .await
            .unwrap();
        let mut tx = store.begin().await.unwrap();
        apply_employment_change(
            &mut tx,
            &owner,
            boss.id,
            EmploymentChange {
                status: Some(WorkerStatus::Terminated),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();

        let mut report = new_worker(e.id, "Ada", "Lovelace");
        report.manager_id = Some(boss.id);
        assert_eq!(
            fields(create_worker(&store, &owner, report).await),
            ["manager_id"]
        );

        // A -> B is fine; B -> A closes a loop.
        let a = create_worker(&store, &owner, new_worker(e.id, "Ann", "A"))
            .await
            .unwrap();
        let b = create_worker(&store, &owner, new_worker(e.id, "Ben", "B"))
            .await
            .unwrap();
        let mut tx = store.begin().await.unwrap();
        apply_employment_change(
            &mut tx,
            &owner,
            a.id,
            EmploymentChange {
                manager_id: Some(Some(b.id)),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        let mut tx = store.begin().await.unwrap();
        let loop_back = EmploymentChange {
            manager_id: Some(Some(a.id)),
            ..Default::default()
        };
        assert_eq!(
            fields(apply_employment_change(&mut tx, &owner, b.id, loop_back).await),
            ["manager_id"]
        );
        tx.rollback().await.unwrap();
    }

    #[tokio::test]
    async fn profile_patch_merges_custom_fields() {
        use hrms_core::custom_fields::{
            CustomEntity, FieldType, NewCustomFieldDef, UpdateCustomFieldDef,
        };
        let (store, owner) = setup().await;
        let e = employer(&store, &owner).await;
        let def = |key: &str| NewCustomFieldDef {
            entity: CustomEntity::Worker,
            key: key.into(),
            label: key.into(),
            field_type: FieldType::Text,
            options: None,
            required: None,
            help_text: None,
            position: None,
        };
        crate::custom_fields::create_custom_field(&store, &owner, def("badge"))
            .await
            .unwrap();
        let shirt = crate::custom_fields::create_custom_field(&store, &owner, def("shirt"))
            .await
            .unwrap();
        let mut input = new_worker(e.id, "Ada", "Lovelace");
        input
            .custom_fields
            .insert("badge".into(), serde_json::json!("A1"));
        input
            .custom_fields
            .insert("shirt".into(), serde_json::json!("M"));
        let w = create_worker(&store, &owner, input).await.unwrap();

        // A patch with one key keeps the others.
        let patch = |v: serde_json::Value| UpdateWorkerProfile {
            custom_fields: Some(v.as_object().unwrap().clone()),
            ..Default::default()
        };
        let p = update_worker_profile(
            &store,
            &owner,
            w.id,
            patch(serde_json::json!({"shirt": "L"})),
        )
        .await
        .unwrap();
        assert_eq!(
            p.custom_fields,
            serde_json::json!({"badge": "A1", "shirt": "L"})
                .as_object()
                .unwrap()
                .clone()
        );

        // After a field is deactivated, a GET-then-PATCH round trip still works.
        crate::custom_fields::update_custom_field(
            &store,
            &owner,
            shirt.id,
            UpdateCustomFieldDef {
                active: Some(false),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let got = get_worker(&store, &owner, w.id).await.unwrap();
        let round = update_worker_profile(
            &store,
            &owner,
            w.id,
            UpdateWorkerProfile {
                custom_fields: Some(got.custom_fields.clone()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(round.custom_fields, got.custom_fields);
        // Changing the inactive field is rejected.
        assert_eq!(
            fields(
                update_worker_profile(
                    &store,
                    &owner,
                    w.id,
                    patch(serde_json::json!({"shirt": "XL"}))
                )
                .await
            ),
            ["custom_fields.shirt"]
        );
    }
}
