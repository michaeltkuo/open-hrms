//! WP-504: training items, completions, assignments and certification expiry (TRN-1..3).
//! Reads: `TrainingRead`, or the worker themselves. Writes: `TrainingManage`, except that a worker may
//! record their own completion with a proof document (unverified). Expiry reminders run from a
//! scheduled pass with no actor (`send_expiry_reminders`).
use std::collections::HashMap;

use chrono::{DateTime, Duration, NaiveDate, Utc};
use hrms_core::auth::{Actor, Permission};
use hrms_core::ids::new_id;
use hrms_core::notifications::NewNotification;
use hrms_core::training::*;
use hrms_core::{Error, FieldError, Result};
use serde_json::json;
use uuid::Uuid;

use crate::Store;
use crate::audit;
use crate::db::{Tx, db_err, now};
use crate::notifications::notify;
use crate::scopes;
use crate::webhooks::emit;

const ITEM: &str = "training_item";
const RECORD: &str = "training_record";
const ASSIGNMENT: &str = "training_assignment";
/// The link in notifications and emails sent to a worker.
const WORKER_LINK: &str = "/me/training";

const ITEM_COLS: &str = "id, organization_id, name, kind, description, valid_for_days, required_for_role_ids, active, created_at, updated_at";
const RECORD_COLS: &str = "id, organization_id, worker_id, item_id, completed_on, expires_on, document_id, certificate_number, verified_by, created_at";
const ASSIGNMENT_COLS: &str =
    "id, organization_id, worker_id, item_id, due_on, status, assigned_by, created_at";

fn invalid(field: &str, message: &str) -> Error {
    Error::Validation(vec![FieldError::new(field, message)])
}

/// True when the actor is a person acting on their own worker record.
fn is_self(actor: &Actor, worker_id: Uuid) -> bool {
    actor.is_human() && actor.is_self(worker_id)
}

/// Read rule for one worker's training: that worker, or `TrainingRead`.
fn require_read_or_self(actor: &Actor, worker_id: Uuid) -> Result<()> {
    if is_self(actor, worker_id) {
        return Ok(());
    }
    actor.require(Permission::TrainingRead)
}

/// Scope check for one worker's training (PLT-2). Self and unscoped actors always pass.
async fn ensure_in_scope(store: &Store, actor: &Actor, worker_id: Uuid) -> Result<()> {
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    scopes::require_in_scope(&mut conn, actor, worker_id).await
}

/// Removes repeats, keeping the first occurrence of each id.
fn dedupe(ids: &[Uuid]) -> Vec<Uuid> {
    let mut out: Vec<Uuid> = Vec::with_capacity(ids.len());
    for id in ids {
        if !out.contains(id) {
            out.push(*id);
        }
    }
    out
}

// ---------- rows ----------

#[derive(sqlx::FromRow)]
struct ItemRow {
    id: Uuid,
    organization_id: Uuid,
    name: String,
    kind: String,
    description: Option<String>,
    valid_for_days: Option<i32>,
    required_for_role_ids: String,
    active: bool,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

fn to_item(r: ItemRow) -> Result<TrainingItem> {
    let kind = ItemKind::parse(&r.kind)
        .ok_or_else(|| Error::internal("unknown training kind in database"))?;
    let required_for_role_ids: Vec<Uuid> =
        serde_json::from_str(&r.required_for_role_ids).map_err(Error::internal)?;
    Ok(TrainingItem {
        id: r.id,
        organization_id: r.organization_id,
        name: r.name,
        kind,
        description: r.description,
        valid_for_days: r.valid_for_days,
        required_for_role_ids,
        active: r.active,
        created_at: r.created_at,
        updated_at: r.updated_at,
    })
}

#[derive(sqlx::FromRow)]
struct RecordRow {
    id: Uuid,
    organization_id: Uuid,
    worker_id: Uuid,
    item_id: Uuid,
    completed_on: NaiveDate,
    expires_on: Option<NaiveDate>,
    document_id: Option<Uuid>,
    certificate_number: Option<String>,
    verified_by: Option<Uuid>,
    created_at: DateTime<Utc>,
}

impl From<RecordRow> for Record {
    fn from(r: RecordRow) -> Self {
        Record {
            id: r.id,
            organization_id: r.organization_id,
            worker_id: r.worker_id,
            item_id: r.item_id,
            completed_on: r.completed_on,
            expires_on: r.expires_on,
            document_id: r.document_id,
            certificate_number: r.certificate_number,
            verified_by: r.verified_by,
            created_at: r.created_at,
        }
    }
}

#[derive(sqlx::FromRow)]
struct AssignmentRow {
    id: Uuid,
    organization_id: Uuid,
    worker_id: Uuid,
    item_id: Uuid,
    due_on: NaiveDate,
    status: String,
    assigned_by: Uuid,
    created_at: DateTime<Utc>,
}

fn to_assignment(r: AssignmentRow) -> Result<Assignment> {
    let status = AssignmentStatus::parse(&r.status)
        .ok_or_else(|| Error::internal("unknown assignment status in database"))?;
    Ok(Assignment {
        id: r.id,
        organization_id: r.organization_id,
        worker_id: r.worker_id,
        item_id: r.item_id,
        due_on: r.due_on,
        status,
        assigned_by: r.assigned_by,
        created_at: r.created_at,
    })
}

// ---------- lookups (take a connection or a transaction) ----------

async fn find_item(
    conn: &mut sqlx::sqlite::SqliteConnection,
    org: Uuid,
    id: Uuid,
) -> Result<Option<TrainingItem>> {
    sqlx::query_as::<_, ItemRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {ITEM_COLS} FROM training_items WHERE organization_id = ? AND id = ?"
    )))
    .bind(org)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)?
    .map(to_item)
    .transpose()
}

async fn load_item(
    conn: &mut sqlx::sqlite::SqliteConnection,
    org: Uuid,
    id: Uuid,
) -> Result<TrainingItem> {
    find_item(conn, org, id).await?.ok_or(Error::NotFound(ITEM))
}

async fn all_items(
    conn: &mut sqlx::sqlite::SqliteConnection,
    org: Uuid,
) -> Result<Vec<TrainingItem>> {
    sqlx::query_as::<_, ItemRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {ITEM_COLS} FROM training_items WHERE organization_id = ? ORDER BY name, id"
    )))
    .bind(org)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?
    .into_iter()
    .map(to_item)
    .collect()
}

async fn all_records(conn: &mut sqlx::sqlite::SqliteConnection, org: Uuid) -> Result<Vec<Record>> {
    let rows = sqlx::query_as::<_, RecordRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {RECORD_COLS} FROM training_records WHERE organization_id = ? ORDER BY completed_on, id"
    )))
    .bind(org)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;
    Ok(rows.into_iter().map(Record::from).collect())
}

async fn worker_records(
    conn: &mut sqlx::sqlite::SqliteConnection,
    org: Uuid,
    worker_id: Uuid,
) -> Result<Vec<Record>> {
    let rows = sqlx::query_as::<_, RecordRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {RECORD_COLS} FROM training_records
         WHERE organization_id = ? AND worker_id = ? ORDER BY completed_on, id"
    )))
    .bind(org)
    .bind(worker_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;
    Ok(rows.into_iter().map(Record::from).collect())
}

async fn worker_exists(
    conn: &mut sqlx::sqlite::SqliteConnection,
    org: Uuid,
    worker_id: Uuid,
) -> Result<bool> {
    let n: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM workers WHERE organization_id = ? AND id = ?")
            .bind(org)
            .bind(worker_id)
            .fetch_one(&mut *conn)
            .await
            .map_err(db_err)?;
    Ok(n > 0)
}

/// Job roles from the worker's current compensation agreement (the version in force `on`).
async fn current_role_ids(
    conn: &mut sqlx::sqlite::SqliteConnection,
    org: Uuid,
    worker_id: Uuid,
    on: NaiveDate,
) -> Result<Vec<Uuid>> {
    let rows: Vec<(Uuid,)> = sqlx::query_as(
        "SELECT DISTINCT pl.role_id FROM pay_lines pl
         WHERE pl.organization_id = ? AND pl.role_id IS NOT NULL
           AND pl.agreement_id = (
               SELECT ca.id FROM compensation_agreements ca
               WHERE ca.organization_id = ? AND ca.worker_id = ? AND ca.effective_date <= ?
               ORDER BY ca.effective_date DESC, ca.version DESC LIMIT 1)",
    )
    .bind(org)
    .bind(org)
    .bind(worker_id)
    .bind(on)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;
    Ok(rows.into_iter().map(|(id,)| id).collect())
}

/// Checks that each job role exists in the organization.
async fn check_roles_exist(
    conn: &mut sqlx::sqlite::SqliteConnection,
    org: Uuid,
    role_ids: &[Uuid],
) -> Result<()> {
    for id in role_ids {
        let n: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM job_roles WHERE organization_id = ? AND id = ?",
        )
        .bind(org)
        .bind(id)
        .fetch_one(&mut *conn)
        .await
        .map_err(db_err)?;
        if n == 0 {
            return Err(invalid("required_for_role_ids", "unknown job role"));
        }
    }
    Ok(())
}

/// Checks a proof document: it must exist, belong to this worker, be a certification, and not be archived.
async fn check_proof_document(
    conn: &mut sqlx::sqlite::SqliteConnection,
    org: Uuid,
    document_id: Uuid,
    worker_id: Uuid,
) -> Result<()> {
    let row: Option<(Option<Uuid>, String, Option<DateTime<Utc>>)> = sqlx::query_as(
        "SELECT worker_id, category, archived_at FROM documents WHERE organization_id = ? AND id = ?",
    )
    .bind(org)
    .bind(document_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)?;
    match row {
        None => Err(invalid("document_id", "does not exist")),
        Some((w, _, _)) if w != Some(worker_id) => {
            Err(invalid("document_id", "must be a document of this worker"))
        }
        Some((_, category, _)) if category != "certification" => {
            Err(invalid("document_id", "must be a certification document"))
        }
        Some((_, _, Some(_))) => Err(invalid("document_id", "is archived")),
        Some(_) => Ok(()),
    }
}

/// Sends an in-app notification to each active user linked to the worker, and an email to the worker
/// when the worker has an address. Inside the caller's transaction.
async fn notify_worker(
    tx: &mut Tx,
    org: Uuid,
    worker_id: Uuid,
    kind: &str,
    title: &str,
    body: &str,
) -> Result<()> {
    let users: Vec<(Uuid,)> = sqlx::query_as(
        "SELECT id FROM users WHERE organization_id = ? AND worker_id = ? AND active = 1 ORDER BY id",
    )
    .bind(org)
    .bind(worker_id)
    .fetch_all(&mut **tx)
    .await
    .map_err(db_err)?;
    for (user_id,) in users {
        notify(
            tx,
            NewNotification {
                organization_id: org,
                user_id: Some(user_id),
                email_to: None,
                kind: kind.into(),
                title: title.into(),
                body: body.into(),
                link: Some(WORKER_LINK.into()),
            },
        )
        .await?;
    }
    let email: Option<(Option<String>,)> =
        sqlx::query_as("SELECT email FROM workers WHERE organization_id = ? AND id = ?")
            .bind(org)
            .bind(worker_id)
            .fetch_optional(&mut **tx)
            .await
            .map_err(db_err)?;
    if let Some((Some(to),)) = email {
        notify(
            tx,
            NewNotification {
                organization_id: org,
                user_id: None,
                email_to: Some(to),
                kind: kind.into(),
                title: title.into(),
                body: body.into(),
                link: Some(WORKER_LINK.into()),
            },
        )
        .await?;
    }
    Ok(())
}

/// The latest record per (worker, item) pair, as `current_record` judges it.
fn current_per_pair(records: &[Record]) -> Vec<Record> {
    let mut groups: HashMap<(Uuid, Uuid), Vec<&Record>> = HashMap::new();
    for r in records {
        groups.entry((r.worker_id, r.item_id)).or_default().push(r);
    }
    groups
        .values()
        .filter_map(|group| current_record(group))
        .collect()
}

// ---------- items ----------

/// Creates a training item (or certification) in the catalog. `TrainingManage`.
pub async fn create_item(
    store: &Store,
    actor: &Actor,
    input: NewTrainingItem,
) -> Result<TrainingItem> {
    actor.require(Permission::TrainingManage)?;
    validate_new_item(&input)?;
    let t = now();
    let item = TrainingItem {
        id: new_id(),
        organization_id: actor.organization_id,
        name: input.name.trim().to_string(),
        kind: input.kind,
        description: input.description,
        valid_for_days: input.valid_for_days,
        required_for_role_ids: dedupe(&input.required_for_role_ids),
        active: true,
        created_at: t,
        updated_at: t,
    };
    let roles = serde_json::to_string(&item.required_for_role_ids).map_err(Error::internal)?;
    let mut tx = store.begin().await?;
    check_roles_exist(&mut tx, actor.organization_id, &item.required_for_role_ids).await?;
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "INSERT INTO training_items ({ITEM_COLS}) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"
    )))
    .bind(item.id)
    .bind(item.organization_id)
    .bind(&item.name)
    .bind(item.kind.as_str())
    .bind(&item.description)
    .bind(item.valid_for_days)
    .bind(&roles)
    .bind(item.active)
    .bind(item.created_at)
    .bind(item.updated_at)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    audit::record(
        &mut tx,
        actor,
        "create",
        ITEM,
        item.id,
        None::<&()>,
        Some(&item),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(item)
}

/// All training items, active and inactive. `TrainingRead`.
pub async fn list_items(store: &Store, actor: &Actor) -> Result<Vec<TrainingItem>> {
    actor.require(Permission::TrainingRead)?;
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    all_items(&mut conn, actor.organization_id).await
}

/// Changes an item. Absent fields are kept. `TrainingManage`.
pub async fn update_item(
    store: &Store,
    actor: &Actor,
    id: Uuid,
    input: UpdateTrainingItem,
) -> Result<TrainingItem> {
    actor.require(Permission::TrainingManage)?;
    validate_update_item(&input)?;
    let org = actor.organization_id;
    let before = {
        let mut conn = store.pool.acquire().await.map_err(db_err)?;
        load_item(&mut conn, org, id).await?
    };
    let mut after = before.clone();
    if let Some(name) = input.name {
        after.name = name.trim().to_string();
    }
    if let Some(kind) = input.kind {
        after.kind = kind;
    }
    if let Some(description) = input.description {
        after.description = description;
    }
    if let Some(days) = input.valid_for_days {
        after.valid_for_days = days;
    }
    if let Some(roles) = input.required_for_role_ids {
        after.required_for_role_ids = dedupe(&roles);
    }
    if let Some(active) = input.active {
        after.active = active;
    }
    after.updated_at = now();
    let roles = serde_json::to_string(&after.required_for_role_ids).map_err(Error::internal)?;
    let mut tx = store.begin().await?;
    check_roles_exist(&mut tx, org, &after.required_for_role_ids).await?;
    sqlx::query(
        "UPDATE training_items SET name = ?, kind = ?, description = ?, valid_for_days = ?,
         required_for_role_ids = ?, active = ?, updated_at = ? WHERE organization_id = ? AND id = ?",
    )
    .bind(&after.name)
    .bind(after.kind.as_str())
    .bind(&after.description)
    .bind(after.valid_for_days)
    .bind(&roles)
    .bind(after.active)
    .bind(after.updated_at)
    .bind(org)
    .bind(id)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    audit::record(
        &mut tx,
        actor,
        "update",
        ITEM,
        id,
        Some(&before),
        Some(&after),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(after)
}

// ---------- assignments ----------

/// Asks a worker to complete an item by a due date, and notifies the worker. `TrainingManage`.
pub async fn assign(store: &Store, actor: &Actor, input: NewAssignment) -> Result<Assignment> {
    actor.require(Permission::TrainingManage)?;
    validate_new_assignment(&input)?;
    let org = actor.organization_id;
    let mut tx = store.begin().await?;
    let item = find_item(&mut tx, org, input.item_id)
        .await?
        .ok_or_else(|| invalid("item_id", "does not exist"))?;
    if !item.active {
        return Err(invalid("item_id", "is inactive"));
    }
    if !worker_exists(&mut tx, org, input.worker_id).await? {
        return Err(invalid("worker_id", "does not exist"));
    }
    scopes::require_in_scope(&mut tx, actor, input.worker_id).await?;
    let a = Assignment {
        id: new_id(),
        organization_id: org,
        worker_id: input.worker_id,
        item_id: input.item_id,
        due_on: input.due_on,
        status: AssignmentStatus::Open,
        assigned_by: actor.user_id,
        created_at: now(),
    };
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "INSERT INTO training_assignments ({ASSIGNMENT_COLS}) VALUES (?, ?, ?, ?, ?, ?, ?, ?)"
    )))
    .bind(a.id)
    .bind(a.organization_id)
    .bind(a.worker_id)
    .bind(a.item_id)
    .bind(a.due_on)
    .bind(a.status.as_str())
    .bind(a.assigned_by)
    .bind(a.created_at)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    let title = format!("Training due: {}", item.name);
    let body = format!("Please complete {} by {}.", item.name, a.due_on);
    notify_worker(
        &mut tx,
        org,
        a.worker_id,
        "training.assigned",
        &title,
        &body,
    )
    .await?;
    audit::record(
        &mut tx,
        actor,
        "create",
        ASSIGNMENT,
        a.id,
        None::<&()>,
        Some(&a),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(a)
}

/// Assignments, optionally for one worker and one status. Without a `worker_id` the actor needs
/// `TrainingRead`; a worker may list their own.
pub async fn list_assignments(
    store: &Store,
    actor: &Actor,
    worker_id: Option<Uuid>,
    status: Option<AssignmentStatus>,
) -> Result<Vec<Assignment>> {
    match worker_id {
        Some(w) if is_self(actor, w) => {}
        _ => actor.require(Permission::TrainingRead)?,
    }
    let scope = {
        let mut conn = store.pool.acquire().await.map_err(db_err)?;
        if let Some(w) = worker_id {
            scopes::require_in_scope(&mut conn, actor, w).await?;
        }
        scopes::with_self(scopes::worker_scope(&mut conn, actor).await?, actor)
    };
    let (scope_sql, scope_ids) = scopes::scope_clause("worker_id", &scope);
    let status = status.map(|s| s.as_str());
    let mut query = sqlx::query_as::<_, AssignmentRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {ASSIGNMENT_COLS} FROM training_assignments
         WHERE organization_id = ?
           AND (? IS NULL OR worker_id = ?)
           AND (? IS NULL OR status = ?){scope_sql}
         ORDER BY due_on, id"
    )))
    .bind(actor.organization_id)
    .bind(worker_id)
    .bind(worker_id)
    .bind(status)
    .bind(status);
    for id in &scope_ids {
        query = query.bind(*id);
    }
    let rows = query.fetch_all(&store.pool).await.map_err(db_err)?;
    rows.into_iter().map(to_assignment).collect()
}

// ---------- records ----------

/// Records a completion for a worker. A manager (`TrainingManage`) can record for anyone. A worker
/// can record their own completion; it needs a proof document and stays unverified. Closes the
/// worker's open assignments for the same item.
pub async fn record_completion(
    store: &Store,
    actor: &Actor,
    worker_id: Uuid,
    input: NewRecord,
) -> Result<Record> {
    let self_service = is_self(actor, worker_id);
    if !self_service {
        actor.require(Permission::TrainingManage)?;
    }
    validate_new_record(&input)?;
    if self_service && input.document_id.is_none() {
        return Err(invalid(
            "document_id",
            "is required when a worker records their own completion",
        ));
    }
    let org = actor.organization_id;
    let mut tx = store.begin().await?;
    if !worker_exists(&mut tx, org, worker_id).await? {
        return Err(Error::NotFound("worker"));
    }
    scopes::require_in_scope(&mut tx, actor, worker_id).await?;
    let item = find_item(&mut tx, org, input.item_id)
        .await?
        .ok_or_else(|| invalid("item_id", "does not exist"))?;
    if let Some(doc) = input.document_id {
        check_proof_document(&mut tx, org, doc, worker_id).await?;
    }
    let r = Record {
        id: new_id(),
        organization_id: org,
        worker_id,
        item_id: item.id,
        completed_on: input.completed_on,
        expires_on: expiry_for(input.completed_on, item.valid_for_days, input.expires_on),
        document_id: input.document_id,
        certificate_number: input.certificate_number,
        verified_by: None,
        created_at: now(),
    };
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "INSERT INTO training_records ({RECORD_COLS}) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"
    )))
    .bind(r.id)
    .bind(r.organization_id)
    .bind(r.worker_id)
    .bind(r.item_id)
    .bind(r.completed_on)
    .bind(r.expires_on)
    .bind(r.document_id)
    .bind(&r.certificate_number)
    .bind(r.verified_by)
    .bind(r.created_at)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    sqlx::query(
        "UPDATE training_assignments SET status = 'done'
         WHERE organization_id = ? AND worker_id = ? AND item_id = ? AND status = 'open'",
    )
    .bind(org)
    .bind(worker_id)
    .bind(item.id)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    audit::record(
        &mut tx,
        actor,
        "create",
        RECORD,
        r.id,
        None::<&()>,
        Some(&r),
    )
    .await?;
    emit(
        &mut tx,
        org,
        "training.completed",
        json!({ "record_id": r.id, "worker_id": worker_id, "item_id": item.id }),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(r)
}

/// One worker's completions. `TrainingRead`, or the worker themselves.
pub async fn list_records(store: &Store, actor: &Actor, worker_id: Uuid) -> Result<Vec<Record>> {
    require_read_or_self(actor, worker_id)?;
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    scopes::require_in_scope(&mut conn, actor, worker_id).await?;
    worker_records(&mut conn, actor.organization_id, worker_id).await
}

/// Marks a completion as verified by the actor. Verifying twice changes nothing. `TrainingManage`.
pub async fn verify_record(store: &Store, actor: &Actor, record_id: Uuid) -> Result<Record> {
    actor.require(Permission::TrainingManage)?;
    let org = actor.organization_id;
    let before: Record = {
        let mut conn = store.pool.acquire().await.map_err(db_err)?;
        sqlx::query_as::<_, RecordRow>(sqlx::AssertSqlSafe(format!(
            "SELECT {RECORD_COLS} FROM training_records WHERE organization_id = ? AND id = ?"
        )))
        .bind(org)
        .bind(record_id)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db_err)?
        .ok_or(Error::NotFound(RECORD))?
        .into()
    };
    ensure_in_scope(store, actor, before.worker_id).await?;
    if before.verified_by.is_some() {
        return Ok(before);
    }
    let mut after = before.clone();
    after.verified_by = Some(actor.user_id);
    let mut tx = store.begin().await?;
    sqlx::query(
        "UPDATE training_records SET verified_by = ? WHERE organization_id = ? AND id = ? AND verified_by IS NULL",
    )
    .bind(actor.user_id)
    .bind(org)
    .bind(record_id)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    audit::record(
        &mut tx,
        actor,
        "verify",
        RECORD,
        record_id,
        Some(&before),
        Some(&after),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(after)
}

// ---------- standing and expiry ----------

/// The worker's standing on every item required by their current job roles, judged on `today`.
/// `TrainingRead`, or the worker themselves.
pub async fn worker_standing(
    store: &Store,
    actor: &Actor,
    worker_id: Uuid,
    today: NaiveDate,
) -> Result<Vec<ItemStanding>> {
    require_read_or_self(actor, worker_id)?;
    let org = actor.organization_id;
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    if !worker_exists(&mut conn, org, worker_id).await? {
        return Err(Error::NotFound("worker"));
    }
    scopes::require_in_scope(&mut conn, actor, worker_id).await?;
    let roles = current_role_ids(&mut conn, org, worker_id, today).await?;
    let items = all_items(&mut conn, org).await?;
    let records = worker_records(&mut conn, org, worker_id).await?;
    let names: HashMap<Uuid, String> = items.iter().map(|i| (i.id, i.name.clone())).collect();
    Ok(standing(&items, &records, &roles, today)
        .into_iter()
        .map(|(item_id, s)| ItemStanding {
            item_id,
            item_name: names.get(&item_id).cloned().unwrap_or_default(),
            standing: s,
        })
        .collect())
}

/// The self-service view for the signed-in worker: standing, completions and assignments.
/// Forbidden for an actor without a worker record.
pub async fn my_training(
    store: &Store,
    actor: &Actor,
    today: NaiveDate,
) -> Result<TrainingSummary> {
    let Some(worker_id) = actor.worker_id else {
        return Err(Error::Forbidden(
            "only a worker has training records".into(),
        ));
    };
    Ok(TrainingSummary {
        standing: worker_standing(store, actor, worker_id, today).await?,
        records: list_records(store, actor, worker_id).await?,
        assignments: list_assignments(store, actor, Some(worker_id), None).await?,
    })
}

/// A training item as a worker picks it when uploading a certificate (`GET /me/training-items`).
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct TrainingItemChoice {
    pub id: Uuid,
    pub name: String,
    pub kind: ItemKind,
}

/// The active training items the signed-in worker may pick from. No permission beyond having a
/// worker record: the catalog is not sensitive, and a worker needs it to upload a certificate.
/// Forbidden for an actor without a linked worker record.
pub async fn my_training_items(store: &Store, actor: &Actor) -> Result<Vec<TrainingItemChoice>> {
    if actor.worker_id.is_none() {
        return Err(Error::Forbidden(
            "only a worker has training records".into(),
        ));
    }
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    Ok(all_items(&mut conn, actor.organization_id)
        .await?
        .into_iter()
        .filter(|item| item.active)
        .map(|item| TrainingItemChoice {
            id: item.id,
            name: item.name,
            kind: item.kind,
        })
        .collect())
}

/// Current completions that expire on or before `today + within_days` (expired ones included, so
/// they stay listed until renewed). A renewal replaces the completion it renews. `TrainingRead`.
pub async fn expiring(
    store: &Store,
    actor: &Actor,
    within_days: i64,
    today: NaiveDate,
) -> Result<Vec<Record>> {
    actor.require(Permission::TrainingRead)?;
    validate_within_days(within_days)?;
    let cutoff = today + Duration::days(within_days);
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    let scope = scopes::worker_scope(&mut conn, actor).await?;
    let records = all_records(&mut conn, actor.organization_id).await?;
    let mut out: Vec<Record> = current_per_pair(&records)
        .into_iter()
        .filter(|r| r.expires_on.is_some_and(|e| e <= cutoff))
        .filter(|r| scopes::allows(&scope, actor, r.worker_id))
        .collect();
    out.sort_by_key(|r| (r.expires_on, r.id));
    Ok(out)
}

/// Sends expiry reminders for the organization: one at each threshold in `REMINDER_DAYS` (30 and 7
/// days before expiry), each once per completion. Records a `certification.expiring` event and
/// notifies the worker. Run by the scheduler, with no actor. Returns the number of reminders sent.
pub async fn send_expiry_reminders(
    store: &Store,
    organization_id: Uuid,
    today: NaiveDate,
) -> Result<usize> {
    let mut tx = store.begin().await?;
    let records = all_records(&mut tx, organization_id).await?;
    let items = all_items(&mut tx, organization_id).await?;
    let names: HashMap<Uuid, String> = items.into_iter().map(|i| (i.id, i.name)).collect();
    let mut sent = 0;
    for r in current_per_pair(&records) {
        let Some(expires_on) = r.expires_on else {
            continue;
        };
        for days_before in reminders_due(expires_on, today) {
            let already: Option<(i64,)> = sqlx::query_as(
                "SELECT days_before FROM training_reminders WHERE record_id = ? AND days_before = ?",
            )
            .bind(r.id)
            .bind(days_before)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_err)?;
            if already.is_some() {
                continue;
            }
            sqlx::query(
                "INSERT INTO training_reminders (record_id, organization_id, days_before, sent_at)
                 VALUES (?, ?, ?, ?)",
            )
            .bind(r.id)
            .bind(organization_id)
            .bind(days_before)
            .bind(now())
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
            emit(
                &mut tx,
                organization_id,
                "certification.expiring",
                json!({
                    "record_id": r.id,
                    "worker_id": r.worker_id,
                    "item_id": r.item_id,
                    "expires_on": expires_on.to_string(),
                    "days_before": days_before,
                }),
            )
            .await?;
            let name = names.get(&r.item_id).cloned().unwrap_or_default();
            let title = format!("{name} expires in {days_before} days");
            let body = format!("Your {name} expires on {expires_on}. Please renew it.");
            notify_worker(
                &mut tx,
                organization_id,
                r.worker_id,
                "certification.expiring",
                &title,
                &body,
            )
            .await?;
            sent += 1;
        }
    }
    tx.commit().await.map_err(db_err)?;
    Ok(sent)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{actor_with, setup};
    use crate::users::{NewUser, authenticate, create_token, create_user};
    use crate::workers::create_worker;
    use hrms_core::auth::{AccessRole, ActorType};
    use hrms_core::documents::{DocumentCategory, NewDocument, encode_base64};
    use hrms_core::organization::{Address, NewLegalEmployer};
    use hrms_core::workers::{FlsaStatus, NewWorker, WorkerStatus, WorkerType};

    fn today() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, 6).unwrap()
    }

    async fn employer(store: &Store, owner: &Actor) -> Uuid {
        crate::organization::create_legal_employer(
            store,
            owner,
            NewLegalEmployer {
                name: format!("Studio {}", new_id()),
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
        .unwrap()
        .id
    }

    fn worker_input(employer_id: Uuid, email: Option<&str>) -> NewWorker {
        NewWorker {
            legal_first_name: "Ada".into(),
            legal_middle_name: None,
            legal_last_name: "Lovelace".into(),
            preferred_name: None,
            email: email.map(String::from),
            phone: None,
            address: None,
            custom_fields: Default::default(),
            worker_type: WorkerType::Employee,
            status: WorkerStatus::Candidate,
            legal_employer_id: employer_id,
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

    /// A worker record, with `email` when given.
    async fn worker(store: &Store, owner: &Actor, email: Option<&str>) -> Uuid {
        let emp = employer(store, owner).await;
        create_worker(store, owner, worker_input(emp, email))
            .await
            .unwrap()
            .id
    }

    /// A user linked to the worker, with the employee role, and their actor.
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

    async fn new_item(
        store: &Store,
        owner: &Actor,
        days: Option<i32>,
        roles: Vec<Uuid>,
    ) -> TrainingItem {
        create_item(
            store,
            owner,
            NewTrainingItem {
                name: "Forklift".into(),
                kind: ItemKind::Certification,
                description: None,
                valid_for_days: days,
                required_for_role_ids: roles,
            },
        )
        .await
        .unwrap()
    }

    async fn job_role(store: &Store, owner: &Actor) -> Uuid {
        let id = new_id();
        let t = now();
        sqlx::query(
            "INSERT INTO job_roles (id, organization_id, name, default_pay_basis, eligibility, flsa_exempt_eligible, active, created_at, updated_at)
             VALUES (?, ?, ?, 'hourly', 'employees', 0, 1, ?, ?)",
        )
        .bind(id)
        .bind(owner.organization_id)
        .bind(format!("Driver {id}"))
        .bind(t)
        .bind(t)
        .execute(&store.pool)
        .await
        .unwrap();
        id
    }

    /// A current compensation agreement for the worker that pays one line in `role`.
    async fn pay_in_role(store: &Store, owner: &Actor, worker_id: Uuid, role: Uuid) {
        let agreement = new_id();
        let t = now();
        sqlx::query(
            "INSERT INTO compensation_agreements (id, organization_id, worker_id, version, effective_date, notes, source_offer_id, created_by, created_at, updated_at)
             VALUES (?, ?, ?, 1, '2026-01-01', NULL, NULL, ?, ?, ?)",
        )
        .bind(agreement)
        .bind(owner.organization_id)
        .bind(worker_id)
        .bind(owner.user_id)
        .bind(t)
        .bind(t)
        .execute(&store.pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO pay_lines (id, organization_id, agreement_id, position, role_id, basis, amount_cents, unit_label, commission_bps, commission_base, draw_cents, overtime_eligible, description)
             VALUES (?, ?, ?, 0, ?, 'hourly', 1000, NULL, NULL, NULL, NULL, 0, NULL)",
        )
        .bind(new_id())
        .bind(owner.organization_id)
        .bind(agreement)
        .bind(role)
        .execute(&store.pool)
        .await
        .unwrap();
    }

    async fn count(store: &Store, sql: &str) -> i64 {
        sqlx::query_scalar(sqlx::AssertSqlSafe(sql.to_string()))
            .fetch_one(&store.pool)
            .await
            .unwrap()
    }

    fn completion(item: Uuid, on: NaiveDate) -> NewRecord {
        NewRecord {
            item_id: item,
            completed_on: on,
            expires_on: None,
            document_id: None,
            certificate_number: None,
        }
    }

    #[tokio::test]
    async fn items_are_managed_and_read_by_permission() {
        let (store, owner) = setup().await;
        let manager = actor_with(&store, &owner, &[AccessRole::Manager]).await;
        let input = NewTrainingItem {
            name: "First aid".into(),
            kind: ItemKind::Training,
            description: Some("Basic course".into()),
            valid_for_days: Some(730),
            required_for_role_ids: vec![],
        };
        assert!(matches!(
            create_item(&store, &manager, input.clone()).await,
            Err(Error::Forbidden(_))
        ));
        let item = create_item(&store, &owner, input).await.unwrap();
        assert_eq!(item.description.as_deref(), Some("Basic course"));
        // Managers read the catalog; they cannot change it.
        assert_eq!(list_items(&store, &manager).await.unwrap().len(), 1);
        assert!(matches!(
            update_item(
                &store,
                &manager,
                item.id,
                UpdateTrainingItem {
                    active: Some(false),
                    ..Default::default()
                },
            )
            .await,
            Err(Error::Forbidden(_))
        ));
        let updated = update_item(
            &store,
            &owner,
            item.id,
            UpdateTrainingItem {
                valid_for_days: Some(None),
                active: Some(false),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(updated.valid_for_days, None);
        assert!(!updated.active);
    }

    #[tokio::test]
    async fn unknown_job_role_is_a_validation_error() {
        let (store, owner) = setup().await;
        let res = create_item(
            &store,
            &owner,
            NewTrainingItem {
                name: "Forklift".into(),
                kind: ItemKind::Certification,
                description: None,
                valid_for_days: None,
                required_for_role_ids: vec![new_id()],
            },
        )
        .await;
        let Err(Error::Validation(errs)) = res else {
            panic!("expected validation error")
        };
        assert_eq!(errs[0].field, "required_for_role_ids");
    }

    #[tokio::test]
    async fn other_organizations_are_invisible() {
        let (store, owner) = setup().await;
        let item = new_item(&store, &owner, Some(365), vec![]).await;
        let w = worker(&store, &owner, None).await;
        let other = Actor {
            organization_id: new_id(),
            ..owner.clone()
        };
        assert!(list_items(&store, &other).await.unwrap().is_empty());
        assert!(matches!(
            worker_standing(&store, &other, w, today()).await,
            Err(Error::NotFound(_))
        ));
        assert!(matches!(
            verify_record(&store, &other, new_id()).await,
            Err(Error::NotFound(_))
        ));
        assert!(matches!(
            update_item(&store, &other, item.id, UpdateTrainingItem::default()).await,
            Err(Error::NotFound(_))
        ));
    }

    #[tokio::test]
    async fn assignment_notifies_worker_and_rejects_inactive_items() {
        let (store, owner) = setup().await;
        let w = worker(&store, &owner, Some("ada@test.dev")).await;
        let worker_user = worker_actor(&store, &owner, w).await;
        let item = new_item(&store, &owner, Some(365), vec![]).await;
        let a = assign(
            &store,
            &owner,
            NewAssignment {
                worker_id: w,
                item_id: item.id,
                due_on: NaiveDate::from_ymd_opt(2027, 1, 31).unwrap(),
            },
        )
        .await
        .unwrap();
        assert_eq!(a.status, AssignmentStatus::Open);
        // In-app notice for the linked user, and an email to the worker.
        assert_eq!(
            count(
                &store,
                "SELECT COUNT(*) FROM notifications WHERE kind = 'training.assigned'"
            )
            .await,
            1
        );
        assert_eq!(
            count(
                &store,
                "SELECT COUNT(*) FROM email_outbox WHERE subject LIKE 'Training due%'"
            )
            .await,
            1
        );
        // The worker sees their own assignments, but not everyone's.
        assert_eq!(
            list_assignments(&store, &worker_user, Some(w), None)
                .await
                .unwrap()
                .len(),
            1
        );
        let other_worker = worker(&store, &owner, None).await;
        assert!(matches!(
            list_assignments(&store, &worker_user, None, None).await,
            Err(Error::Forbidden(_))
        ));
        assert!(matches!(
            list_assignments(&store, &worker_user, Some(other_worker), None).await,
            Err(Error::Forbidden(_))
        ));

        update_item(
            &store,
            &owner,
            item.id,
            UpdateTrainingItem {
                active: Some(false),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let res = assign(
            &store,
            &owner,
            NewAssignment {
                worker_id: w,
                item_id: item.id,
                due_on: today(),
            },
        )
        .await;
        assert!(matches!(res, Err(Error::Validation(_))));
    }

    #[tokio::test]
    async fn completion_sets_expiry_and_closes_open_assignment() {
        let (store, owner) = setup().await;
        let w = worker(&store, &owner, None).await;
        let item = new_item(&store, &owner, Some(365), vec![]).await;
        let a = assign(
            &store,
            &owner,
            NewAssignment {
                worker_id: w,
                item_id: item.id,
                due_on: today(),
            },
        )
        .await
        .unwrap();
        let rec = record_completion(
            &store,
            &owner,
            w,
            NewRecord {
                certificate_number: Some("CERT-1".into()),
                ..completion(item.id, NaiveDate::from_ymd_opt(2026, 1, 1).unwrap())
            },
        )
        .await
        .unwrap();
        assert_eq!(
            rec.expires_on,
            Some(NaiveDate::from_ymd_opt(2027, 1, 1).unwrap())
        );
        assert_eq!(rec.certificate_number.as_deref(), Some("CERT-1"));
        assert_eq!(rec.verified_by, None);
        let closed = list_assignments(&store, &owner, Some(w), None)
            .await
            .unwrap();
        assert_eq!(closed.len(), 1);
        assert_eq!(closed[0].id, a.id);
        assert_eq!(closed[0].status, AssignmentStatus::Done);
        assert_eq!(
            list_assignments(&store, &owner, None, Some(AssignmentStatus::Open))
                .await
                .unwrap()
                .len(),
            0
        );
        assert_eq!(
            count(
                &store,
                "SELECT COUNT(*) FROM webhook_events WHERE event = 'training.completed'"
            )
            .await,
            1
        );
    }

    #[tokio::test]
    async fn explicit_expiry_wins_and_must_not_precede_completion() {
        let (store, owner) = setup().await;
        let w = worker(&store, &owner, None).await;
        let item = new_item(&store, &owner, Some(365), vec![]).await;
        let rec = record_completion(
            &store,
            &owner,
            w,
            NewRecord {
                expires_on: Some(NaiveDate::from_ymd_opt(2028, 1, 1).unwrap()),
                ..completion(item.id, NaiveDate::from_ymd_opt(2026, 1, 1).unwrap())
            },
        )
        .await
        .unwrap();
        assert_eq!(
            rec.expires_on,
            Some(NaiveDate::from_ymd_opt(2028, 1, 1).unwrap())
        );
        let res = record_completion(
            &store,
            &owner,
            w,
            NewRecord {
                expires_on: Some(NaiveDate::from_ymd_opt(2025, 1, 1).unwrap()),
                ..completion(item.id, NaiveDate::from_ymd_opt(2026, 1, 1).unwrap())
            },
        )
        .await;
        assert!(matches!(res, Err(Error::Validation(_))));
    }

    #[tokio::test]
    async fn self_record_needs_proof_and_stays_unverified() {
        let (store, owner) = setup().await;
        let w = worker(&store, &owner, None).await;
        let other = worker(&store, &owner, None).await;
        let me = worker_actor(&store, &owner, w).await;
        let item = new_item(&store, &owner, None, vec![]).await;

        // Without a proof document the worker's own record is refused.
        assert!(matches!(
            record_completion(&store, &me, w, completion(item.id, today())).await,
            Err(Error::Validation(_))
        ));
        // A worker cannot record for someone else.
        assert!(matches!(
            record_completion(&store, &me, other, completion(item.id, today())).await,
            Err(Error::Forbidden(_))
        ));

        let doc = crate::documents::upload_document(
            &store,
            &me,
            NewDocument {
                worker_id: Some(w),
                category: DocumentCategory::Certification,
                title: "Forklift card".into(),
                filename: "card.pdf".into(),
                content_type: "application/pdf".into(),
                content_base64: encode_base64(b"proof"),
                expires_on: None,
                confidential: false,
            },
        )
        .await
        .unwrap();
        let rec = record_completion(
            &store,
            &me,
            w,
            NewRecord {
                document_id: Some(doc.id),
                ..completion(item.id, today())
            },
        )
        .await
        .unwrap();
        assert_eq!(rec.verified_by, None);
        assert_eq!(rec.document_id, Some(doc.id));

        // A proof document of another worker, or of the wrong category, is refused.
        let other_doc = crate::documents::upload_document(
            &store,
            &owner,
            NewDocument {
                worker_id: Some(other),
                category: DocumentCategory::Certification,
                title: "Other card".into(),
                filename: "other.pdf".into(),
                content_type: "application/pdf".into(),
                content_base64: encode_base64(b"x"),
                expires_on: None,
                confidential: false,
            },
        )
        .await
        .unwrap();
        assert!(matches!(
            record_completion(
                &store,
                &owner,
                w,
                NewRecord {
                    document_id: Some(other_doc.id),
                    ..completion(item.id, today())
                },
            )
            .await,
            Err(Error::Validation(_))
        ));
    }

    #[tokio::test]
    async fn verification_needs_permission_and_is_idempotent() {
        let (store, owner) = setup().await;
        let w = worker(&store, &owner, None).await;
        let item = new_item(&store, &owner, None, vec![]).await;
        let rec = record_completion(&store, &owner, w, completion(item.id, today()))
            .await
            .unwrap();
        let employee = actor_with(&store, &owner, &[AccessRole::Employee]).await;
        assert!(matches!(
            verify_record(&store, &employee, rec.id).await,
            Err(Error::Forbidden(_))
        ));
        let v = verify_record(&store, &owner, rec.id).await.unwrap();
        assert_eq!(v.verified_by, Some(owner.user_id));
        let again = verify_record(&store, &owner, rec.id).await.unwrap();
        assert_eq!(again, v);
        assert_eq!(
            count(
                &store,
                "SELECT COUNT(*) FROM audit_log WHERE action = 'verify'"
            )
            .await,
            1
        );
    }

    #[tokio::test]
    async fn standing_follows_current_role_and_records() {
        let (store, owner) = setup().await;
        let w = worker(&store, &owner, None).await;
        let role = job_role(&store, &owner).await;
        let required = new_item(&store, &owner, Some(365), vec![role]).await;
        let optional = new_item(&store, &owner, Some(365), vec![]).await;

        // Not yet paid in the role: nothing is required.
        assert!(
            worker_standing(&store, &owner, w, today())
                .await
                .unwrap()
                .is_empty()
        );

        pay_in_role(&store, &owner, w, role).await;
        let out = worker_standing(&store, &owner, w, today()).await.unwrap();
        assert_eq!(
            out,
            vec![ItemStanding {
                item_id: required.id,
                item_name: "Forklift".into(),
                standing: Standing::Missing,
            }]
        );
        assert!(out.iter().all(|s| s.item_id != optional.id));

        record_completion(
            &store,
            &owner,
            w,
            completion(required.id, today() - Duration::days(340)),
        )
        .await
        .unwrap();
        // Expires in 25 days: expiring soon.
        let out = worker_standing(&store, &owner, w, today()).await.unwrap();
        assert_eq!(out[0].standing, Standing::ExpiringSoon);
        // Judged a year on, the same record has expired.
        let out = worker_standing(&store, &owner, w, today() + Duration::days(60))
            .await
            .unwrap();
        assert_eq!(out[0].standing, Standing::Expired);
        // A renewal makes the worker current again.
        record_completion(&store, &owner, w, completion(required.id, today()))
            .await
            .unwrap();
        let out = worker_standing(&store, &owner, w, today()).await.unwrap();
        assert_eq!(out[0].standing, Standing::Current);
    }

    #[tokio::test]
    async fn my_training_needs_a_worker_record() {
        let (store, owner) = setup().await;
        assert!(matches!(
            my_training(&store, &owner, today()).await,
            Err(Error::Forbidden(_))
        ));
        let w = worker(&store, &owner, None).await;
        let me = worker_actor(&store, &owner, w).await;
        let summary = my_training(&store, &me, today()).await.unwrap();
        assert!(summary.standing.is_empty());
        assert!(summary.records.is_empty());
        assert!(summary.assignments.is_empty());
    }

    #[tokio::test]
    async fn my_training_items_are_active_items_for_a_linked_worker() {
        let (store, owner) = setup().await;
        let active = new_item(&store, &owner, None, vec![]).await;
        let retired = create_item(
            &store,
            &owner,
            NewTrainingItem {
                name: "Old safety course".into(),
                kind: ItemKind::Training,
                description: None,
                valid_for_days: None,
                required_for_role_ids: vec![],
            },
        )
        .await
        .unwrap();
        update_item(
            &store,
            &owner,
            retired.id,
            UpdateTrainingItem {
                active: Some(false),
                ..Default::default()
            },
        )
        .await
        .unwrap();

        let w = worker(&store, &owner, None).await;
        let me = worker_actor(&store, &owner, w).await;
        let choices = my_training_items(&store, &me).await.unwrap();
        assert_eq!(choices.len(), 1);
        assert_eq!(choices[0].id, active.id);
        assert_eq!(choices[0].name, "Forklift");
        assert_eq!(choices[0].kind, ItemKind::Certification);

        // A person without a worker record is refused, even with training permissions.
        assert!(matches!(
            my_training_items(&store, &owner).await,
            Err(Error::Forbidden(_))
        ));

        // Items of another organization are never offered.
        let other_org = Actor {
            organization_id: new_id(),
            ..me.clone()
        };
        assert!(
            my_training_items(&store, &other_org)
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn expiring_list_uses_current_completion_and_window() {
        let (store, owner) = setup().await;
        let w = worker(&store, &owner, None).await;
        let item = new_item(&store, &owner, Some(365), vec![]).await;
        record_completion(
            &store,
            &owner,
            w,
            completion(item.id, today() - Duration::days(350)),
        )
        .await
        .unwrap();
        // 15 days left: inside a 30-day window, outside a 10-day one.
        assert_eq!(
            expiring(&store, &owner, 30, today()).await.unwrap().len(),
            1
        );
        assert!(
            expiring(&store, &owner, 10, today())
                .await
                .unwrap()
                .is_empty()
        );
        // A renewal replaces it.
        record_completion(&store, &owner, w, completion(item.id, today()))
            .await
            .unwrap();
        assert!(
            expiring(&store, &owner, 30, today())
                .await
                .unwrap()
                .is_empty()
        );
        assert!(matches!(
            expiring(&store, &owner, 4000, today()).await,
            Err(Error::Validation(_))
        ));
        let manager = actor_with(&store, &owner, &[AccessRole::Manager]).await;
        assert!(expiring(&store, &manager, 30, today()).await.is_ok());
        let employee = actor_with(&store, &owner, &[AccessRole::Employee]).await;
        assert!(matches!(
            expiring(&store, &employee, 30, today()).await,
            Err(Error::Forbidden(_))
        ));
    }

    #[tokio::test]
    async fn reminders_are_sent_once_per_threshold() {
        let (store, owner) = setup().await;
        let w = worker(&store, &owner, Some("ada@test.dev")).await;
        let item = new_item(&store, &owner, Some(365), vec![]).await;
        // Expires in 30 days.
        record_completion(
            &store,
            &owner,
            w,
            completion(item.id, today() - Duration::days(335)),
        )
        .await
        .unwrap();

        assert_eq!(
            send_expiry_reminders(&store, owner.organization_id, today())
                .await
                .unwrap(),
            1
        );
        assert_eq!(
            send_expiry_reminders(&store, owner.organization_id, today())
                .await
                .unwrap(),
            0
        );

        // Seven days left: the 7-day threshold is new, the 30-day one is not sent again.
        let later = today() + Duration::days(23);
        assert_eq!(
            send_expiry_reminders(&store, owner.organization_id, later)
                .await
                .unwrap(),
            1
        );
        assert_eq!(
            send_expiry_reminders(&store, owner.organization_id, later)
                .await
                .unwrap(),
            0
        );

        assert_eq!(
            count(
                &store,
                "SELECT COUNT(*) FROM webhook_events WHERE event = 'certification.expiring'"
            )
            .await,
            2
        );
        assert_eq!(
            count(
                &store,
                "SELECT COUNT(*) FROM notifications WHERE kind = 'certification.expiring'"
            )
            .await,
            0,
            "the worker here has no linked user, only an email"
        );
        assert_eq!(
            count(
                &store,
                "SELECT COUNT(*) FROM email_outbox WHERE subject LIKE '%expires in%'"
            )
            .await,
            2
        );
    }

    #[tokio::test]
    async fn reminders_skip_superseded_completions() {
        let (store, owner) = setup().await;
        let w = worker(&store, &owner, None).await;
        let item = new_item(&store, &owner, Some(365), vec![]).await;
        record_completion(
            &store,
            &owner,
            w,
            completion(item.id, today() - Duration::days(335)),
        )
        .await
        .unwrap();
        record_completion(&store, &owner, w, completion(item.id, today()))
            .await
            .unwrap();
        assert_eq!(
            send_expiry_reminders(&store, owner.organization_id, today())
                .await
                .unwrap(),
            0
        );
    }

    #[tokio::test]
    async fn reminders_are_scoped_to_their_organization() {
        let (store, owner) = setup().await;
        let w = worker(&store, &owner, None).await;
        let item = new_item(&store, &owner, Some(365), vec![]).await;
        record_completion(
            &store,
            &owner,
            w,
            completion(item.id, today() - Duration::days(335)),
        )
        .await
        .unwrap();
        assert_eq!(
            send_expiry_reminders(&store, new_id(), today())
                .await
                .unwrap(),
            0
        );
    }
}
