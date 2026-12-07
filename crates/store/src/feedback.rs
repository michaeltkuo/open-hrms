//! Feedback notes, one-on-ones and goals (WP-501; FBK-1..5, FBK-7).
//!
//! Permissions:
//! - Writes need `FeedbackWrite` (managers, HR, owners). A worker may create their own goals and
//!   add check-ins to their own goals (`actor.is_self`).
//! - Reads need `FeedbackRead`, except that a worker reads their own feedback (`actor.is_self`) and
//!   sees only what is shared with them.
//!
//! Who may read a feedback note (FBK-2, see `note_visible`):
//! - `HrOnly`: HR and owners, humans only. Agents never see it, and authors do not see it unless
//!   they are HR. Every read of an `HrOnly` note is written to the audit log as `view`.
//! - `Private` / `Shared`: HR and owners; the author; managers above the worker (walking up to 20
//!   links) and managers above the author; and, for `Shared`, the worker.
//!
//! One-on-ones: HR, the manager who held it, and the worker when `shared`.
//! Goals: the worker, HR, and managers above the worker.
//!
//! Every function here takes its own connection or transaction. Read helpers release a pooled
//! connection before a transaction starts (the in-memory test store has one connection).
use chrono::{DateTime, NaiveDate, Utc};
use hrms_core::auth::{AccessRole, Actor, Permission};
use hrms_core::feedback::*;
use hrms_core::ids::new_id;
use hrms_core::workers::WorkerType;
use hrms_core::{Error, FieldError, Result};
use sqlx::sqlite::SqliteConnection;
use uuid::Uuid;

use crate::Store;
use crate::audit;
use crate::db::{db_err, now};
use crate::scopes;

const NOTE: &str = "feedback_note";
const ONE_ON_ONE: &str = "one_on_one";
const GOAL: &str = "goal";
const WORKER: &str = "worker";

fn corrupt(what: &str) -> Error {
    Error::Internal(format!("corrupt {what} in database"))
}

fn missing(field: &str) -> Error {
    Error::Validation(vec![FieldError::new(field, "does not exist")])
}

/// HR and owners, the roles that see every note (except `HrOnly` for agents).
fn is_hr(actor: &Actor) -> bool {
    actor.roles.contains(&AccessRole::HrAdmin) || actor.roles.contains(&AccessRole::Owner)
}

// ---------- management chain and worker helpers ----------

/// The manager of a worker in the organization, or `None` when the worker has no manager.
async fn manager_of(
    conn: &mut SqliteConnection,
    org: Uuid,
    worker_id: Uuid,
) -> Result<Option<Uuid>> {
    let row: Option<(Option<Uuid>,)> =
        sqlx::query_as("SELECT manager_id FROM workers WHERE organization_id = ? AND id = ?")
            .bind(org)
            .bind(worker_id)
            .fetch_optional(&mut *conn)
            .await
            .map_err(db_err)?;
    Ok(row.and_then(|(m,)| m))
}

/// True when `manager` is above `subject` in the management chain. Follows at most
/// `MANAGER_CHAIN_MAX` manager links, so corrupt data cannot loop forever.
async fn in_chain(
    conn: &mut SqliteConnection,
    org: Uuid,
    subject: Uuid,
    manager: Uuid,
) -> Result<bool> {
    let mut current = manager_of(&mut *conn, org, subject).await?;
    for _ in 0..MANAGER_CHAIN_MAX {
        let Some(node) = current else {
            return Ok(false);
        };
        if node == manager {
            return Ok(true);
        }
        current = manager_of(&mut *conn, org, node).await?;
    }
    Ok(false)
}

/// The type of a worker in the organization, or NotFound.
async fn worker_type_of(
    conn: &mut SqliteConnection,
    org: Uuid,
    worker_id: Uuid,
) -> Result<WorkerType> {
    let row: Option<(String,)> =
        sqlx::query_as("SELECT worker_type FROM workers WHERE organization_id = ? AND id = ?")
            .bind(org)
            .bind(worker_id)
            .fetch_optional(&mut *conn)
            .await
            .map_err(db_err)?;
    let (ty,) = row.ok_or(Error::NotFound(WORKER))?;
    WorkerType::parse(&ty).ok_or_else(|| corrupt("worker type"))
}

/// The worker linked to a user, if any.
async fn worker_of_user(
    conn: &mut SqliteConnection,
    org: Uuid,
    user_id: Uuid,
) -> Result<Option<Uuid>> {
    let row: Option<(Option<Uuid>,)> =
        sqlx::query_as("SELECT worker_id FROM users WHERE organization_id = ? AND id = ?")
            .bind(org)
            .bind(user_id)
            .fetch_optional(&mut *conn)
            .await
            .map_err(db_err)?;
    Ok(row.and_then(|(w,)| w))
}

/// Whether the actor may see a worker's goals: the worker, HR, or a manager above the worker.
async fn may_see_goals(
    conn: &mut SqliteConnection,
    actor: &Actor,
    worker_id: Uuid,
) -> Result<bool> {
    if actor.is_self(worker_id) {
        return Ok(true);
    }
    if !actor.has(Permission::FeedbackRead) {
        return Ok(false);
    }
    if is_hr(actor) {
        return Ok(true);
    }
    // A scoped manager sees the workers in their scope (reports and user_scopes rows). Unscoped
    // actors keep the management-chain rule.
    match scopes::worker_scope(&mut *conn, actor).await? {
        Some(set) => Ok(set.contains(&worker_id)),
        None => match actor.worker_id {
            Some(me) => in_chain(conn, actor.organization_id, worker_id, me).await,
            None => Ok(false),
        },
    }
}

/// Checks the optional shift and event references exist in the organization. They belong to
/// WP-302, so the check is made here rather than by a foreign key.
async fn check_refs(
    conn: &mut SqliteConnection,
    org: Uuid,
    shift_id: Option<Uuid>,
    event_id: Option<Uuid>,
) -> Result<()> {
    if let Some(id) = shift_id {
        let (n,): (i64,) =
            sqlx::query_as("SELECT COUNT(*) FROM shifts WHERE organization_id = ? AND id = ?")
                .bind(org)
                .bind(id)
                .fetch_one(&mut *conn)
                .await
                .map_err(db_err)?;
        if n == 0 {
            return Err(missing("shift_id"));
        }
    }
    if let Some(id) = event_id {
        let (n,): (i64,) =
            sqlx::query_as("SELECT COUNT(*) FROM events WHERE organization_id = ? AND id = ?")
                .bind(org)
                .bind(id)
                .fetch_one(&mut *conn)
                .await
                .map_err(db_err)?;
        if n == 0 {
            return Err(missing("event_id"));
        }
    }
    Ok(())
}

// ---------- feedback notes ----------

#[derive(sqlx::FromRow)]
struct NoteRow {
    id: Uuid,
    organization_id: Uuid,
    worker_id: Uuid,
    author_user_id: Uuid,
    kind: String,
    visibility: String,
    body: String,
    shift_id: Option<Uuid>,
    event_id: Option<Uuid>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

const NOTE_COLS: &str = "id, organization_id, worker_id, author_user_id, kind, visibility, body, shift_id, event_id, created_at, updated_at";

fn note_from_row(r: NoteRow) -> Result<FeedbackNote> {
    Ok(FeedbackNote {
        kind: NoteKind::parse(&r.kind).ok_or_else(|| corrupt("note kind"))?,
        visibility: Visibility::parse(&r.visibility).ok_or_else(|| corrupt("note visibility"))?,
        id: r.id,
        organization_id: r.organization_id,
        worker_id: r.worker_id,
        author_user_id: r.author_user_id,
        body: r.body,
        shift_id: r.shift_id,
        event_id: r.event_id,
        created_at: r.created_at,
        updated_at: r.updated_at,
    })
}

async fn load_note(conn: &mut SqliteConnection, org: Uuid, id: Uuid) -> Result<FeedbackNote> {
    let row = sqlx::query_as::<_, NoteRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {NOTE_COLS} FROM feedback_notes WHERE organization_id = ? AND id = ?"
    )))
    .bind(org)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)?;
    row.map(note_from_row)
        .transpose()?
        .ok_or(Error::NotFound(NOTE))
}

/// Whether the actor may read a note (FBK-2). See the module doc for the rules.
async fn note_visible(
    conn: &mut SqliteConnection,
    actor: &Actor,
    note: &FeedbackNote,
) -> Result<bool> {
    if note.visibility == Visibility::HrOnly {
        return Ok(actor.is_human() && is_hr(actor));
    }
    if is_hr(actor) {
        return Ok(true);
    }
    if note.visibility == Visibility::Shared && actor.is_self(note.worker_id) {
        return Ok(true);
    }
    if note.author_user_id == actor.user_id {
        return Ok(true);
    }
    if !actor.has(Permission::FeedbackRead) {
        return Ok(false);
    }
    let Some(me) = actor.worker_id else {
        return Ok(false);
    };
    if in_chain(&mut *conn, actor.organization_id, note.worker_id, me).await? {
        return Ok(true);
    }
    match worker_of_user(&mut *conn, actor.organization_id, note.author_user_id).await? {
        Some(author_worker) => in_chain(&mut *conn, actor.organization_id, author_worker, me).await,
        None => Ok(false),
    }
}

/// Creates a feedback note about a worker. The worker's type must fit the note kind (FBK-7).
pub async fn create_feedback_note(
    store: &Store,
    actor: &Actor,
    worker_id: Uuid,
    input: NewFeedbackNote,
) -> Result<FeedbackNote> {
    actor.require(Permission::FeedbackWrite)?;
    validate_new_feedback_note(&input)?;
    let org = actor.organization_id;
    let mut tx = store.begin().await?;
    let worker_type = worker_type_of(&mut tx, org, worker_id).await?;
    scopes::require_in_scope(&mut tx, actor, worker_id).await?;
    check_kind_for_worker(input.kind, worker_type)?;
    check_refs(&mut tx, org, input.shift_id, input.event_id).await?;
    let t = now();
    let note = FeedbackNote {
        id: new_id(),
        organization_id: org,
        worker_id,
        author_user_id: actor.user_id,
        kind: input.kind,
        visibility: input.visibility,
        body: input.body.trim().to_string(),
        shift_id: input.shift_id,
        event_id: input.event_id,
        created_at: t,
        updated_at: t,
    };
    sqlx::query(
        "INSERT INTO feedback_notes (id, organization_id, worker_id, author_user_id, kind, visibility, body, shift_id, event_id, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(note.id)
    .bind(note.organization_id)
    .bind(note.worker_id)
    .bind(note.author_user_id)
    .bind(note.kind.as_str())
    .bind(note.visibility.as_str())
    .bind(&note.body)
    .bind(note.shift_id)
    .bind(note.event_id)
    .bind(note.created_at)
    .bind(note.updated_at)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    audit::record(
        &mut tx,
        actor,
        "create",
        NOTE,
        note.id,
        None::<&()>,
        Some(&note),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(note)
}

/// The feedback notes about a worker that the actor may read, newest first. Reading an `HrOnly`
/// note is recorded in the audit log.
pub async fn list_feedback_notes(
    store: &Store,
    actor: &Actor,
    worker_id: Uuid,
) -> Result<Vec<FeedbackNote>> {
    if !actor.is_self(worker_id) {
        actor.require(Permission::FeedbackRead)?;
    }
    let org = actor.organization_id;
    let visible = {
        let mut conn = store.pool.acquire().await.map_err(db_err)?;
        worker_type_of(&mut conn, org, worker_id).await?;
        scopes::require_in_scope(&mut conn, actor, worker_id).await?;
        let rows = sqlx::query_as::<_, NoteRow>(sqlx::AssertSqlSafe(format!(
            "SELECT {NOTE_COLS} FROM feedback_notes WHERE organization_id = ? AND worker_id = ? ORDER BY created_at DESC, id"
        )))
        .bind(org)
        .bind(worker_id)
        .fetch_all(&mut *conn)
        .await
        .map_err(db_err)?;
        let mut visible = Vec::new();
        for row in rows {
            let note = note_from_row(row)?;
            if note_visible(&mut conn, actor, &note).await? {
                visible.push(note);
            }
        }
        visible
    };
    let hr_only: Vec<Uuid> = visible
        .iter()
        .filter(|n| n.visibility == Visibility::HrOnly)
        .map(|n| n.id)
        .collect();
    if !hr_only.is_empty() {
        let mut tx = store.begin().await?;
        for id in hr_only {
            audit::record(&mut tx, actor, "view", NOTE, id, None::<&()>, None::<&()>).await?;
        }
        tx.commit().await.map_err(db_err)?;
    }
    Ok(visible)
}

/// Changes a note's kind, visibility or body. Only the author may, within 24 hours of creating it.
pub async fn update_feedback_note(
    store: &Store,
    actor: &Actor,
    id: Uuid,
    input: UpdateFeedbackNote,
) -> Result<FeedbackNote> {
    actor.require(Permission::FeedbackWrite)?;
    validate_update_feedback_note(&input)?;
    let org = actor.organization_id;
    let mut tx = store.begin().await?;
    let before = load_note(&mut tx, org, id).await?;
    scopes::require_in_scope(&mut tx, actor, before.worker_id).await?;
    if before.author_user_id != actor.user_id {
        return Err(Error::Forbidden(
            "only the author can change this note".into(),
        ));
    }
    if !edit_window_open(before.created_at, now()) {
        return Err(Error::Conflict(format!(
            "the {EDIT_WINDOW_HOURS}-hour edit window has closed"
        )));
    }
    if let Some(kind) = input.kind {
        let worker_type = worker_type_of(&mut tx, org, before.worker_id).await?;
        check_kind_for_worker(kind, worker_type)?;
    }
    let mut after = before.clone();
    if let Some(kind) = input.kind {
        after.kind = kind;
    }
    if let Some(visibility) = input.visibility {
        after.visibility = visibility;
    }
    if let Some(body) = input.body {
        after.body = body.trim().to_string();
    }
    after.updated_at = now();
    sqlx::query(
        "UPDATE feedback_notes SET kind = ?, visibility = ?, body = ?, updated_at = ? WHERE organization_id = ? AND id = ?",
    )
    .bind(after.kind.as_str())
    .bind(after.visibility.as_str())
    .bind(&after.body)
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
        NOTE,
        id,
        Some(&before),
        Some(&after),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(after)
}

// ---------- one-on-ones ----------

#[derive(sqlx::FromRow)]
struct OneOnOneRow {
    id: Uuid,
    organization_id: Uuid,
    worker_id: Uuid,
    manager_user_id: Uuid,
    held_on: NaiveDate,
    notes: String,
    shared: bool,
    action_items: String,
    next_on: Option<NaiveDate>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

const ONE_ON_ONE_COLS: &str = "id, organization_id, worker_id, manager_user_id, held_on, notes, shared, action_items, next_on, created_at, updated_at";

fn one_on_one_from_row(r: OneOnOneRow) -> Result<OneOnOne> {
    Ok(OneOnOne {
        action_items: serde_json::from_str(&r.action_items).map_err(|_| corrupt("action items"))?,
        id: r.id,
        organization_id: r.organization_id,
        worker_id: r.worker_id,
        manager_user_id: r.manager_user_id,
        held_on: r.held_on,
        notes: r.notes,
        shared: r.shared,
        next_on: r.next_on,
        created_at: r.created_at,
        updated_at: r.updated_at,
    })
}

async fn load_one_on_one(conn: &mut SqliteConnection, org: Uuid, id: Uuid) -> Result<OneOnOne> {
    let row = sqlx::query_as::<_, OneOnOneRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {ONE_ON_ONE_COLS} FROM one_on_ones WHERE organization_id = ? AND id = ?"
    )))
    .bind(org)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)?;
    row.map(one_on_one_from_row)
        .transpose()?
        .ok_or(Error::NotFound(ONE_ON_ONE))
}

/// HR, the manager who held the one-on-one, and the worker when it is shared.
fn one_on_one_visible(actor: &Actor, o: &OneOnOne) -> bool {
    is_hr(actor) || o.manager_user_id == actor.user_id || (o.shared && actor.is_self(o.worker_id))
}

/// Records a one-on-one with a worker. The actor becomes its manager.
pub async fn create_one_on_one(
    store: &Store,
    actor: &Actor,
    worker_id: Uuid,
    input: NewOneOnOne,
) -> Result<OneOnOne> {
    actor.require(Permission::FeedbackWrite)?;
    validate_new_one_on_one(&input)?;
    let org = actor.organization_id;
    let mut tx = store.begin().await?;
    worker_type_of(&mut tx, org, worker_id).await?;
    scopes::require_in_scope(&mut tx, actor, worker_id).await?;
    let t = now();
    let o = OneOnOne {
        id: new_id(),
        organization_id: org,
        worker_id,
        manager_user_id: actor.user_id,
        held_on: input.held_on,
        notes: input.notes,
        shared: input.shared,
        action_items: input.action_items,
        next_on: input.next_on,
        created_at: t,
        updated_at: t,
    };
    let items = serde_json::to_string(&o.action_items).map_err(Error::internal)?;
    sqlx::query(
        "INSERT INTO one_on_ones (id, organization_id, worker_id, manager_user_id, held_on, notes, shared, action_items, next_on, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(o.id)
    .bind(o.organization_id)
    .bind(o.worker_id)
    .bind(o.manager_user_id)
    .bind(o.held_on)
    .bind(&o.notes)
    .bind(o.shared)
    .bind(items)
    .bind(o.next_on)
    .bind(o.created_at)
    .bind(o.updated_at)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    audit::record(
        &mut tx,
        actor,
        "create",
        ONE_ON_ONE,
        o.id,
        None::<&()>,
        Some(&o),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(o)
}

/// The one-on-ones the actor may read about a worker, newest first.
pub async fn list_one_on_ones(
    store: &Store,
    actor: &Actor,
    worker_id: Uuid,
) -> Result<Vec<OneOnOne>> {
    if !actor.is_self(worker_id) {
        actor.require(Permission::FeedbackRead)?;
    }
    let org = actor.organization_id;
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    worker_type_of(&mut conn, org, worker_id).await?;
    scopes::require_in_scope(&mut conn, actor, worker_id).await?;
    let rows = sqlx::query_as::<_, OneOnOneRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {ONE_ON_ONE_COLS} FROM one_on_ones WHERE organization_id = ? AND worker_id = ? ORDER BY held_on DESC, id"
    )))
    .bind(org)
    .bind(worker_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;
    let mut out = Vec::new();
    for row in rows {
        let o = one_on_one_from_row(row)?;
        if one_on_one_visible(actor, &o) {
            out.push(o);
        }
    }
    Ok(out)
}

/// Changes a one-on-one. HR and the manager who held it may; others get `Forbidden`.
pub async fn update_one_on_one(
    store: &Store,
    actor: &Actor,
    id: Uuid,
    input: UpdateOneOnOne,
) -> Result<OneOnOne> {
    actor.require(Permission::FeedbackWrite)?;
    validate_update_one_on_one(&input)?;
    let org = actor.organization_id;
    let mut tx = store.begin().await?;
    let before = load_one_on_one(&mut tx, org, id).await?;
    scopes::require_in_scope(&mut tx, actor, before.worker_id).await?;
    if !is_hr(actor) && before.manager_user_id != actor.user_id {
        return Err(Error::Forbidden(
            "only the manager who held this one-on-one can change it".into(),
        ));
    }
    let mut after = before.clone();
    if let Some(held) = input.held_on {
        after.held_on = held;
    }
    if let Some(notes) = input.notes {
        after.notes = notes;
    }
    if let Some(shared) = input.shared {
        after.shared = shared;
    }
    if let Some(items) = input.action_items {
        after.action_items = items;
    }
    if let Some(next) = input.next_on {
        after.next_on = next;
    }
    after.updated_at = now();
    let items = serde_json::to_string(&after.action_items).map_err(Error::internal)?;
    sqlx::query(
        "UPDATE one_on_ones SET held_on = ?, notes = ?, shared = ?, action_items = ?, next_on = ?, updated_at = ?
         WHERE organization_id = ? AND id = ?",
    )
    .bind(after.held_on)
    .bind(&after.notes)
    .bind(after.shared)
    .bind(items)
    .bind(after.next_on)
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
        ONE_ON_ONE,
        id,
        Some(&before),
        Some(&after),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(after)
}

// ---------- goals ----------

#[derive(sqlx::FromRow)]
struct GoalRow {
    id: Uuid,
    organization_id: Uuid,
    worker_id: Uuid,
    title: String,
    description: Option<String>,
    due: Option<NaiveDate>,
    status: String,
    created_by: Uuid,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

const GOAL_COLS: &str = "id, organization_id, worker_id, title, description, due, status, created_by, created_at, updated_at";

fn goal_from_row(r: GoalRow) -> Result<Goal> {
    Ok(Goal {
        status: GoalStatus::parse(&r.status).ok_or_else(|| corrupt("goal status"))?,
        id: r.id,
        organization_id: r.organization_id,
        worker_id: r.worker_id,
        title: r.title,
        description: r.description,
        due: r.due,
        created_by: r.created_by,
        created_at: r.created_at,
        updated_at: r.updated_at,
    })
}

async fn load_goal(conn: &mut SqliteConnection, org: Uuid, id: Uuid) -> Result<Goal> {
    let row = sqlx::query_as::<_, GoalRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {GOAL_COLS} FROM goals WHERE organization_id = ? AND id = ?"
    )))
    .bind(org)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)?;
    row.map(goal_from_row)
        .transpose()?
        .ok_or(Error::NotFound(GOAL))
}

/// Sets a goal for a worker. The worker may set their own; others need `FeedbackWrite`.
pub async fn create_goal(
    store: &Store,
    actor: &Actor,
    worker_id: Uuid,
    input: NewGoal,
) -> Result<Goal> {
    if !actor.is_self(worker_id) {
        actor.require(Permission::FeedbackWrite)?;
    }
    validate_new_goal(&input)?;
    let org = actor.organization_id;
    let mut tx = store.begin().await?;
    worker_type_of(&mut tx, org, worker_id).await?;
    scopes::require_in_scope(&mut tx, actor, worker_id).await?;
    let t = now();
    let goal = Goal {
        id: new_id(),
        organization_id: org,
        worker_id,
        title: input.title.trim().to_string(),
        description: input.description,
        due: input.due,
        status: GoalStatus::Active,
        created_by: actor.user_id,
        created_at: t,
        updated_at: t,
    };
    sqlx::query(
        "INSERT INTO goals (id, organization_id, worker_id, title, description, due, status, created_by, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(goal.id)
    .bind(goal.organization_id)
    .bind(goal.worker_id)
    .bind(&goal.title)
    .bind(&goal.description)
    .bind(goal.due)
    .bind(goal.status.as_str())
    .bind(goal.created_by)
    .bind(goal.created_at)
    .bind(goal.updated_at)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    audit::record(
        &mut tx,
        actor,
        "create",
        GOAL,
        goal.id,
        None::<&()>,
        Some(&goal),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(goal)
}

/// A worker's goals, newest first. Empty when the actor may not see the worker's goals.
pub async fn list_goals(store: &Store, actor: &Actor, worker_id: Uuid) -> Result<Vec<Goal>> {
    if !actor.is_self(worker_id) {
        actor.require(Permission::FeedbackRead)?;
    }
    let org = actor.organization_id;
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    worker_type_of(&mut conn, org, worker_id).await?;
    if !may_see_goals(&mut conn, actor, worker_id).await? {
        return Ok(Vec::new());
    }
    let rows = sqlx::query_as::<_, GoalRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {GOAL_COLS} FROM goals WHERE organization_id = ? AND worker_id = ? ORDER BY created_at DESC, id"
    )))
    .bind(org)
    .bind(worker_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;
    rows.into_iter().map(goal_from_row).collect()
}

/// Changes a goal's title, description, due date or status. Needs `FeedbackWrite` and sight of
/// the worker's goals.
pub async fn update_goal(
    store: &Store,
    actor: &Actor,
    id: Uuid,
    input: UpdateGoal,
) -> Result<Goal> {
    actor.require(Permission::FeedbackWrite)?;
    validate_update_goal(&input)?;
    let org = actor.organization_id;
    let mut tx = store.begin().await?;
    let before = load_goal(&mut tx, org, id).await?;
    if !may_see_goals(&mut tx, actor, before.worker_id).await? {
        return Err(Error::Forbidden(
            "goal is outside your management chain".into(),
        ));
    }
    let mut after = before.clone();
    if let Some(title) = input.title {
        after.title = title.trim().to_string();
    }
    if let Some(description) = input.description {
        after.description = description;
    }
    if let Some(due) = input.due {
        after.due = due;
    }
    if let Some(status) = input.status {
        after.status = status;
    }
    after.updated_at = now();
    sqlx::query(
        "UPDATE goals SET title = ?, description = ?, due = ?, status = ?, updated_at = ? WHERE organization_id = ? AND id = ?",
    )
    .bind(&after.title)
    .bind(&after.description)
    .bind(after.due)
    .bind(after.status.as_str())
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
        GOAL,
        id,
        Some(&before),
        Some(&after),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(after)
}

/// Adds a progress check-in to a goal. The worker may check in on their own goals; others need
/// `FeedbackWrite` and sight of the worker's goals.
pub async fn add_goal_check_in(
    store: &Store,
    actor: &Actor,
    goal_id: Uuid,
    input: NewGoalCheckIn,
) -> Result<GoalCheckIn> {
    validate_new_goal_check_in(&input)?;
    let org = actor.organization_id;
    let mut tx = store.begin().await?;
    let goal = load_goal(&mut tx, org, goal_id).await?;
    let allowed = actor.is_self(goal.worker_id)
        || (actor.has(Permission::FeedbackWrite)
            && may_see_goals(&mut tx, actor, goal.worker_id).await?);
    if !allowed {
        return Err(Error::Forbidden(
            "goal is outside your management chain".into(),
        ));
    }
    let check_in = GoalCheckIn {
        id: new_id(),
        goal_id,
        author_user_id: actor.user_id,
        note: input.note.trim().to_string(),
        progress_percent: input.progress_percent,
        at: now(),
    };
    sqlx::query(
        "INSERT INTO goal_check_ins (id, organization_id, goal_id, author_user_id, note, progress_percent, at)
         VALUES (?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(check_in.id)
    .bind(org)
    .bind(check_in.goal_id)
    .bind(check_in.author_user_id)
    .bind(&check_in.note)
    .bind(i64::from(check_in.progress_percent))
    .bind(check_in.at)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    audit::record(
        &mut tx,
        actor,
        "check_in",
        GOAL,
        goal_id,
        None::<&()>,
        Some(&check_in),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(check_in)
}

#[derive(sqlx::FromRow)]
struct CheckInRow {
    id: Uuid,
    goal_id: Uuid,
    author_user_id: Uuid,
    note: String,
    progress_percent: i32,
    at: DateTime<Utc>,
}

/// The check-ins on a goal, oldest first. Same visibility as reading the goal (`list_goals`): the worker,
/// HR, and managers above the worker. Others get an empty list; a non-self caller needs `FeedbackRead`.
pub async fn list_goal_check_ins(
    store: &Store,
    actor: &Actor,
    goal_id: Uuid,
) -> Result<Vec<GoalCheckIn>> {
    let org = actor.organization_id;
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    let goal = load_goal(&mut conn, org, goal_id).await?;
    if !actor.is_self(goal.worker_id) {
        actor.require(Permission::FeedbackRead)?;
    }
    if !may_see_goals(&mut conn, actor, goal.worker_id).await? {
        return Ok(Vec::new());
    }
    let rows = sqlx::query_as::<_, CheckInRow>(
        "SELECT id, goal_id, author_user_id, note, progress_percent, at FROM goal_check_ins
         WHERE organization_id = ? AND goal_id = ? ORDER BY at, id",
    )
    .bind(org)
    .bind(goal_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;
    Ok(rows
        .into_iter()
        .map(|r| GoalCheckIn {
            id: r.id,
            goal_id: r.goal_id,
            author_user_id: r.author_user_id,
            note: r.note,
            progress_percent: r.progress_percent,
            at: r.at,
        })
        .collect())
}

// ---------- self-service ----------

/// What the signed-in worker can see of their own feedback: shared notes, shared one-on-ones and
/// their goals. Empty for a user with no linked worker.
pub async fn my_feedback(store: &Store, actor: &Actor) -> Result<MyFeedback> {
    let org = actor.organization_id;
    let Some(me) = actor.worker_id else {
        return Ok(MyFeedback {
            notes: Vec::new(),
            one_on_ones: Vec::new(),
            goals: Vec::new(),
        });
    };
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    let note_rows = sqlx::query_as::<_, NoteRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {NOTE_COLS} FROM feedback_notes WHERE organization_id = ? AND worker_id = ? AND visibility = 'shared' ORDER BY created_at DESC, id"
    )))
    .bind(org)
    .bind(me)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;
    let one_on_one_rows = sqlx::query_as::<_, OneOnOneRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {ONE_ON_ONE_COLS} FROM one_on_ones WHERE organization_id = ? AND worker_id = ? AND shared = 1 ORDER BY held_on DESC, id"
    )))
    .bind(org)
    .bind(me)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;
    let goal_rows = sqlx::query_as::<_, GoalRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {GOAL_COLS} FROM goals WHERE organization_id = ? AND worker_id = ? ORDER BY created_at DESC, id"
    )))
    .bind(org)
    .bind(me)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;
    Ok(MyFeedback {
        notes: note_rows
            .into_iter()
            .map(note_from_row)
            .collect::<Result<_>>()?,
        one_on_ones: one_on_one_rows
            .into_iter()
            .map(one_on_one_from_row)
            .collect::<Result<_>>()?,
        goals: goal_rows
            .into_iter()
            .map(goal_from_row)
            .collect::<Result<_>>()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audit::AuditQuery;
    use crate::organization::create_legal_employer;
    use crate::testing::setup;
    use crate::users::{NewUser, authenticate, create_token, create_user};
    use crate::workers::create_worker;
    use chrono::Duration;
    use hrms_core::auth::ActorType;
    use hrms_core::organization::{Address, NewLegalEmployer};
    use hrms_core::workers::{ContractorEntity, FlsaStatus, NewWorker, WorkerStatus};

    async fn employer(store: &Store, owner: &Actor) -> Uuid {
        create_legal_employer(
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

    async fn worker(
        store: &Store,
        owner: &Actor,
        employer: Uuid,
        manager: Option<Uuid>,
        worker_type: WorkerType,
    ) -> Uuid {
        let contractor = worker_type == WorkerType::Contractor;
        create_worker(
            store,
            owner,
            NewWorker {
                legal_first_name: "Ana".into(),
                legal_middle_name: None,
                legal_last_name: "Lee".into(),
                preferred_name: None,
                email: Some(format!("{}@test.dev", new_id())),
                phone: None,
                address: None,
                custom_fields: Default::default(),
                worker_type,
                status: WorkerStatus::Candidate,
                legal_employer_id: employer,
                home_location_id: None,
                department_id: None,
                manager_id: manager,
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

    /// A user with the given roles, optionally linked to a worker, acting as a person or an agent.
    async fn actor_for(
        store: &Store,
        owner: &Actor,
        roles: &[AccessRole],
        worker_id: Option<Uuid>,
        kind: ActorType,
    ) -> Actor {
        let u = create_user(
            store,
            owner,
            NewUser {
                email: format!("{}@test.dev", new_id()),
                display_name: "Someone".into(),
                password: None,
                roles: roles.to_vec(),
                worker_id,
            },
        )
        .await
        .unwrap();
        let t = create_token(store, owner, u.id, "test", kind)
            .await
            .unwrap();
        authenticate(store, &t).await.unwrap()
    }

    fn note(kind: NoteKind, visibility: Visibility, body: &str) -> NewFeedbackNote {
        NewFeedbackNote {
            kind,
            visibility,
            body: body.into(),
            shift_id: None,
            event_id: None,
        }
    }

    /// A small hierarchy: top → mgr → report, `outsider` manages nobody in the chain, and a
    /// contractor reports to mgr.
    struct World {
        store: Store,
        owner: Actor,
        mgr: Uuid,
        report: Uuid,
        contractor: Uuid,
        hr: Actor,
        mgr_actor: Actor,
        top_actor: Actor,
        outsider_actor: Actor,
        report_actor: Actor,
        agent_owner: Actor,
    }

    async fn world() -> World {
        let (store, owner) = setup().await;
        let e = employer(&store, &owner).await;
        let top = worker(&store, &owner, e, None, WorkerType::Employee).await;
        let mgr = worker(&store, &owner, e, Some(top), WorkerType::Employee).await;
        let outsider = worker(&store, &owner, e, None, WorkerType::Employee).await;
        let report = worker(&store, &owner, e, Some(mgr), WorkerType::Employee).await;
        let contractor = worker(&store, &owner, e, Some(mgr), WorkerType::Contractor).await;
        let hr = actor_for(
            &store,
            &owner,
            &[AccessRole::HrAdmin],
            None,
            ActorType::User,
        )
        .await;
        let mgr_actor = actor_for(
            &store,
            &owner,
            &[AccessRole::Manager],
            Some(mgr),
            ActorType::User,
        )
        .await;
        let top_actor = actor_for(
            &store,
            &owner,
            &[AccessRole::Manager],
            Some(top),
            ActorType::User,
        )
        .await;
        let outsider_actor = actor_for(
            &store,
            &owner,
            &[AccessRole::Manager],
            Some(outsider),
            ActorType::User,
        )
        .await;
        // The outsider manager is scoped to the shared employer, so the scope check passes and the
        // visibility rules below decide what they can see.
        crate::scopes::add_user_scope(
            &store,
            &owner,
            outsider_actor.user_id,
            hrms_core::scopes::NewUserScope {
                kind: hrms_core::scopes::ScopeKind::LegalEmployer,
                ref_id: e,
            },
        )
        .await
        .unwrap();
        let report_actor = actor_for(
            &store,
            &owner,
            &[AccessRole::Employee],
            Some(report),
            ActorType::User,
        )
        .await;
        let agent_owner =
            actor_for(&store, &owner, &[AccessRole::Owner], None, ActorType::Agent).await;
        World {
            store,
            owner,
            mgr,
            report,
            contractor,
            hr,
            mgr_actor,
            top_actor,
            outsider_actor,
            report_actor,
            agent_owner,
        }
    }

    #[tokio::test]
    async fn visibility_matrix() {
        let w = world().await;
        let cases = [
            (
                Visibility::Private,
                [true, true, true, true, true, false, false],
            ),
            (
                Visibility::Shared,
                [true, true, true, true, true, false, true],
            ),
            (
                Visibility::HrOnly,
                [true, true, false, false, false, false, false],
            ),
        ];
        // Columns: hr, owner, agent owner, author (manager), top manager, outsider manager, worker.
        for (vis, expected) in cases {
            let n = create_feedback_note(
                &w.store,
                &w.mgr_actor,
                w.report,
                note(NoteKind::Coaching, vis, "Hi"),
            )
            .await
            .unwrap();
            let actors = [
                &w.hr,
                &w.owner,
                &w.agent_owner,
                &w.mgr_actor,
                &w.top_actor,
                &w.outsider_actor,
                &w.report_actor,
            ];
            for (actor, want) in actors.iter().zip(expected) {
                let seen = list_feedback_notes(&w.store, actor, w.report)
                    .await
                    .unwrap()
                    .iter()
                    .any(|x| x.id == n.id);
                assert_eq!(seen, want, "{vis:?} as {:?}", actor.roles);
            }
        }
    }

    #[tokio::test]
    async fn contractor_kind_rule_and_input_checks() {
        let w = world().await;
        let s = &w.store;
        let kind_err = |r: Result<FeedbackNote>| match r {
            Err(Error::Validation(e)) => e[0].field.clone(),
            other => panic!("expected validation, got {other:?}"),
        };
        assert_eq!(
            kind_err(
                create_feedback_note(
                    s,
                    &w.mgr_actor,
                    w.contractor,
                    note(NoteKind::Praise, Visibility::Shared, "x")
                )
                .await
            ),
            "kind"
        );
        assert_eq!(
            kind_err(
                create_feedback_note(
                    s,
                    &w.mgr_actor,
                    w.report,
                    note(NoteKind::ContractorPerformance, Visibility::Shared, "x")
                )
                .await
            ),
            "kind"
        );
        assert!(
            create_feedback_note(
                s,
                &w.mgr_actor,
                w.contractor,
                note(
                    NoteKind::ContractorPerformance,
                    Visibility::Shared,
                    "Delivered on time"
                )
            )
            .await
            .is_ok()
        );
        assert!(matches!(
            create_feedback_note(
                s,
                &w.mgr_actor,
                w.report,
                note(NoteKind::Praise, Visibility::Shared, "  ")
            )
            .await,
            Err(Error::Validation(_))
        ));
        assert!(matches!(
            create_feedback_note(
                s,
                &w.mgr_actor,
                new_id(),
                note(NoteKind::Praise, Visibility::Shared, "x")
            )
            .await,
            Err(Error::NotFound(_))
        ));
        let bad_shift = NewFeedbackNote {
            shift_id: Some(new_id()),
            ..note(NoteKind::Praise, Visibility::Shared, "x")
        };
        let Err(Error::Validation(e)) =
            create_feedback_note(s, &w.mgr_actor, w.report, bad_shift).await
        else {
            panic!("unknown shift must be rejected")
        };
        assert_eq!(e[0].field, "shift_id");
        assert!(matches!(
            create_feedback_note(
                s,
                &w.report_actor,
                w.report,
                note(NoteKind::Praise, Visibility::Shared, "x")
            )
            .await,
            Err(Error::Forbidden(_))
        ));
    }

    #[tokio::test]
    async fn reads_need_permission_and_other_orgs_are_invisible() {
        let w = world().await;
        create_feedback_note(
            &w.store,
            &w.mgr_actor,
            w.report,
            note(NoteKind::Praise, Visibility::Shared, "Nice"),
        )
        .await
        .unwrap();
        assert!(matches!(
            list_feedback_notes(&w.store, &w.report_actor, w.mgr).await,
            Err(Error::Forbidden(_))
        ));
        let other = Actor {
            organization_id: new_id(),
            ..w.owner.clone()
        };
        assert!(matches!(
            list_feedback_notes(&w.store, &other, w.report).await,
            Err(Error::NotFound(_))
        ));
    }

    #[tokio::test]
    async fn edit_window_and_author_only() {
        let w = world().await;
        let n = create_feedback_note(
            &w.store,
            &w.mgr_actor,
            w.report,
            note(NoteKind::Observation, Visibility::Private, "Late twice"),
        )
        .await
        .unwrap();
        let updated = update_feedback_note(
            &w.store,
            &w.mgr_actor,
            n.id,
            UpdateFeedbackNote {
                body: Some("Late twice this week".into()),
                visibility: Some(Visibility::Shared),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(updated.body, "Late twice this week");
        assert_eq!(updated.visibility, Visibility::Shared);

        assert!(matches!(
            update_feedback_note(&w.store, &w.top_actor, n.id, UpdateFeedbackNote::default()).await,
            Err(Error::Forbidden(_))
        ));
        assert!(matches!(
            update_feedback_note(
                &w.store,
                &w.mgr_actor,
                n.id,
                UpdateFeedbackNote {
                    kind: Some(NoteKind::ContractorPerformance),
                    ..Default::default()
                },
            )
            .await,
            Err(Error::Validation(_))
        ));

        sqlx::query("UPDATE feedback_notes SET created_at = ? WHERE id = ?")
            .bind(now() - Duration::hours(25))
            .bind(n.id)
            .execute(&w.store.pool)
            .await
            .unwrap();
        assert!(matches!(
            update_feedback_note(
                &w.store,
                &w.mgr_actor,
                n.id,
                UpdateFeedbackNote {
                    body: Some("Too late".into()),
                    ..Default::default()
                }
            )
            .await,
            Err(Error::Conflict(_))
        ));
    }

    #[tokio::test]
    async fn hr_only_reads_are_audited() {
        let w = world().await;
        let n = create_feedback_note(
            &w.store,
            &w.mgr_actor,
            w.report,
            note(NoteKind::Coaching, Visibility::HrOnly, "Sensitive"),
        )
        .await
        .unwrap();
        list_feedback_notes(&w.store, &w.report_actor, w.report)
            .await
            .unwrap();
        let views =
            |log: Vec<crate::audit::AuditEntry>| log.iter().filter(|e| e.action == "view").count();
        let q = AuditQuery {
            entity_id: Some(n.id),
            ..Default::default()
        };
        assert_eq!(
            views(crate::audit::list(&w.store, &w.owner, &q).await.unwrap()),
            0
        );
        list_feedback_notes(&w.store, &w.hr, w.report)
            .await
            .unwrap();
        assert_eq!(
            views(crate::audit::list(&w.store, &w.owner, &q).await.unwrap()),
            1
        );
    }

    #[tokio::test]
    async fn one_on_ones_follow_holder_hr_and_sharing() {
        let w = world().await;
        let input = NewOneOnOne {
            held_on: NaiveDate::from_ymd_opt(2026, 2, 3).unwrap(),
            notes: "Workload and growth".into(),
            shared: false,
            action_items: vec![ActionItem {
                text: "Shadow a shift".into(),
                owner: "worker".into(),
                due: None,
                done: false,
            }],
            next_on: None,
        };
        let o = create_one_on_one(&w.store, &w.mgr_actor, w.report, input)
            .await
            .unwrap();
        assert_eq!(o.manager_user_id, w.mgr_actor.user_id);
        assert!(
            list_one_on_ones(&w.store, &w.report_actor, w.report)
                .await
                .unwrap()
                .is_empty()
        );
        assert!(
            list_one_on_ones(&w.store, &w.top_actor, w.report)
                .await
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            list_one_on_ones(&w.store, &w.hr, w.report)
                .await
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            list_one_on_ones(&w.store, &w.mgr_actor, w.report)
                .await
                .unwrap()
                .len(),
            1
        );

        assert!(matches!(
            update_one_on_one(
                &w.store,
                &w.top_actor,
                o.id,
                UpdateOneOnOne {
                    shared: Some(true),
                    ..Default::default()
                }
            )
            .await,
            Err(Error::Forbidden(_))
        ));
        let shared = update_one_on_one(
            &w.store,
            &w.mgr_actor,
            o.id,
            UpdateOneOnOne {
                shared: Some(true),
                next_on: Some(Some(NaiveDate::from_ymd_opt(2026, 2, 17).unwrap())),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert!(shared.shared);
        assert_eq!(
            list_one_on_ones(&w.store, &w.report_actor, w.report)
                .await
                .unwrap()
                .len(),
            1
        );

        let cleared = update_one_on_one(
            &w.store,
            &w.mgr_actor,
            o.id,
            UpdateOneOnOne {
                next_on: Some(None),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(cleared.next_on, None);
        assert_eq!(cleared.action_items.len(), 1);

        let bad = NewOneOnOne {
            held_on: NaiveDate::from_ymd_opt(2026, 2, 3).unwrap(),
            notes: String::new(),
            shared: false,
            action_items: vec![ActionItem {
                text: "x".into(),
                owner: "peer".into(),
                due: None,
                done: false,
            }],
            next_on: None,
        };
        assert!(matches!(
            create_one_on_one(&w.store, &w.mgr_actor, w.report, bad).await,
            Err(Error::Validation(_))
        ));
    }

    #[tokio::test]
    async fn goals_check_ins_and_chain_visibility() {
        let w = world().await;
        // A manager outside the chain with no scope: the outsider of these assertions.
        let outsider = actor_for(
            &w.store,
            &w.owner,
            &[AccessRole::Manager],
            None,
            ActorType::User,
        )
        .await;
        let goal = create_goal(
            &w.store,
            &w.report_actor,
            w.report,
            NewGoal {
                title: "Close two deals".into(),
                description: Some("  Q1  ".into()),
                due: None,
            },
        )
        .await
        .unwrap();
        assert_eq!(goal.status, GoalStatus::Active);
        assert_eq!(goal.created_by, w.report_actor.user_id);
        assert_eq!(goal.description.as_deref(), Some("  Q1  "));

        assert!(
            list_goals(&w.store, &outsider, w.report)
                .await
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            list_goals(&w.store, &w.top_actor, w.report)
                .await
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            list_goals(&w.store, &w.mgr_actor, w.report)
                .await
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            list_goals(&w.store, &w.report_actor, w.report)
                .await
                .unwrap()
                .len(),
            1
        );

        let check = NewGoalCheckIn {
            note: "Closed one".into(),
            progress_percent: 50,
        };
        let c = add_goal_check_in(&w.store, &w.report_actor, goal.id, check)
            .await
            .unwrap();
        assert_eq!(c.progress_percent, 50);
        assert!(matches!(
            add_goal_check_in(
                &w.store,
                &outsider,
                goal.id,
                NewGoalCheckIn {
                    note: "x".into(),
                    progress_percent: 10
                }
            )
            .await,
            Err(Error::Forbidden(_))
        ));
        assert!(matches!(
            add_goal_check_in(
                &w.store,
                &w.mgr_actor,
                goal.id,
                NewGoalCheckIn {
                    note: "x".into(),
                    progress_percent: 101
                }
            )
            .await,
            Err(Error::Validation(_))
        ));
        add_goal_check_in(
            &w.store,
            &w.mgr_actor,
            goal.id,
            NewGoalCheckIn {
                note: "On track".into(),
                progress_percent: 60,
            },
        )
        .await
        .unwrap();

        assert!(matches!(
            update_goal(
                &w.store,
                &w.report_actor,
                goal.id,
                UpdateGoal {
                    status: Some(GoalStatus::Achieved),
                    ..Default::default()
                }
            )
            .await,
            Err(Error::Forbidden(_))
        ));
        assert!(matches!(
            update_goal(&w.store, &outsider, goal.id, UpdateGoal::default()).await,
            Err(Error::Forbidden(_))
        ));
        let done = update_goal(
            &w.store,
            &w.mgr_actor,
            goal.id,
            UpdateGoal {
                status: Some(GoalStatus::Achieved),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(done.status, GoalStatus::Achieved);
    }

    #[tokio::test]
    async fn goal_check_ins_list_oldest_first_and_follow_goal_visibility() {
        let w = world().await;
        // A manager outside the chain with no scope: the outsider of these assertions.
        let outsider = actor_for(
            &w.store,
            &w.owner,
            &[AccessRole::Manager],
            None,
            ActorType::User,
        )
        .await;
        let goal = create_goal(
            &w.store,
            &w.report_actor,
            w.report,
            NewGoal {
                title: "Ship the report".into(),
                description: None,
                due: None,
            },
        )
        .await
        .unwrap();
        for (note, progress_percent) in [("first", 20), ("second", 60)] {
            add_goal_check_in(
                &w.store,
                &w.report_actor,
                goal.id,
                NewGoalCheckIn {
                    note: note.into(),
                    progress_percent,
                },
            )
            .await
            .unwrap();
            // Keep the two timestamps distinct so the ordering assertion is meaningful.
            std::thread::sleep(std::time::Duration::from_millis(5));
        }

        // The worker sees both, oldest first.
        let list = list_goal_check_ins(&w.store, &w.report_actor, goal.id)
            .await
            .unwrap();
        assert_eq!(
            list.iter().map(|c| c.note.as_str()).collect::<Vec<_>>(),
            ["first", "second"]
        );
        assert_eq!(list[1].progress_percent, 60);
        // A manager above the worker sees both.
        assert_eq!(
            list_goal_check_ins(&w.store, &w.mgr_actor, goal.id)
                .await
                .unwrap()
                .len(),
            2
        );
        // Someone outside the chain sees an empty list, as with the goal itself.
        assert!(
            list_goal_check_ins(&w.store, &outsider, goal.id)
                .await
                .unwrap()
                .is_empty()
        );
        // A non-self user without FeedbackRead is refused; an unknown goal is not found.
        let stranger = actor_for(
            &w.store,
            &w.owner,
            &[AccessRole::Employee],
            None,
            ActorType::User,
        )
        .await;
        assert!(matches!(
            list_goal_check_ins(&w.store, &stranger, goal.id).await,
            Err(Error::Forbidden(_))
        ));
        assert!(matches!(
            list_goal_check_ins(&w.store, &w.mgr_actor, Uuid::nil()).await,
            Err(Error::NotFound(_))
        ));
    }

    #[tokio::test]
    async fn my_feedback_shows_only_what_is_shared() {
        let w = world().await;
        create_feedback_note(
            &w.store,
            &w.mgr_actor,
            w.report,
            note(NoteKind::Praise, Visibility::Shared, "Great demo"),
        )
        .await
        .unwrap();
        create_feedback_note(
            &w.store,
            &w.mgr_actor,
            w.report,
            note(NoteKind::Coaching, Visibility::Private, "Private"),
        )
        .await
        .unwrap();
        create_feedback_note(
            &w.store,
            &w.mgr_actor,
            w.report,
            note(NoteKind::Coaching, Visibility::HrOnly, "HR"),
        )
        .await
        .unwrap();
        create_one_on_one(
            &w.store,
            &w.mgr_actor,
            w.report,
            NewOneOnOne {
                held_on: NaiveDate::from_ymd_opt(2026, 3, 1).unwrap(),
                notes: String::new(),
                shared: true,
                action_items: vec![],
                next_on: None,
            },
        )
        .await
        .unwrap();
        create_goal(
            &w.store,
            &w.report_actor,
            w.report,
            NewGoal {
                title: "Learn".into(),
                description: None,
                due: None,
            },
        )
        .await
        .unwrap();

        let mine = my_feedback(&w.store, &w.report_actor).await.unwrap();
        assert_eq!(mine.notes.len(), 1);
        assert_eq!(mine.notes[0].body, "Great demo");
        assert_eq!(mine.one_on_ones.len(), 1);
        assert_eq!(mine.goals.len(), 1);

        let none = my_feedback(&w.store, &w.owner).await.unwrap();
        assert!(none.notes.is_empty() && none.one_on_ones.is_empty() && none.goals.is_empty());
    }
}
