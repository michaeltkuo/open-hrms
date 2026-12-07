//! WP-305: time clock and time entries (TIME-1, TIME-2, TIME-3, TIME-6). Rules live in `hrms_core::time_entries`.
//!
//! Self-service (`actor.is_self(worker_id)`): clock in/out and breaks (people only), manual entries and
//! edits to the worker's own unlocked entries (each with a reason). Everyone else needs `TimeManage`
//! to write, and `TimeRead` to read other workers' entries.
//!
//! Reads never hold a pool connection while a write transaction is open (the in-memory test pool has a
//! single connection), so every service reads first, then opens the transaction.
use chrono::{DateTime, Duration, NaiveDate, Utc};
use hrms_core::auth::{Actor, Permission};
use hrms_core::ids::new_id;
use hrms_core::time::local_date;
use hrms_core::time_entries::*;
use hrms_core::{Error, FieldError, Result};
use serde_json::json;
use sqlx::SqliteConnection;
use uuid::Uuid;

use crate::Store;
use crate::agreements::current_agreement;
use crate::audit;
use crate::db::{Tx, db_err, now};
use crate::scopes;
use crate::webhooks::emit;

const ENTITY: &str = "time_entry";
const LOCKED: &str = "time entry is locked by an approved timesheet";

const COLS: &str = "id, organization_id, worker_id, role_id, location_id, shift_id, clock_in, clock_out, breaks, source, notes, work_date, locked, voided, created_by, created_at, updated_at";

#[derive(sqlx::FromRow)]
struct EntryRow {
    id: Uuid,
    organization_id: Uuid,
    worker_id: Uuid,
    role_id: Uuid,
    location_id: Option<Uuid>,
    shift_id: Option<Uuid>,
    clock_in: DateTime<Utc>,
    clock_out: Option<DateTime<Utc>>,
    breaks: String,
    source: String,
    notes: Option<String>,
    work_date: NaiveDate,
    locked: bool,
    voided: bool,
    created_by: Uuid,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl TryFrom<EntryRow> for TimeEntry {
    type Error = Error;
    fn try_from(r: EntryRow) -> Result<Self> {
        Ok(TimeEntry {
            id: r.id,
            organization_id: r.organization_id,
            worker_id: r.worker_id,
            role_id: r.role_id,
            location_id: r.location_id,
            shift_id: r.shift_id,
            clock_in: r.clock_in,
            clock_out: r.clock_out,
            breaks: serde_json::from_str(&r.breaks).map_err(Error::internal)?,
            source: EntrySource::parse(&r.source)
                .ok_or_else(|| Error::internal("unknown time entry source"))?,
            notes: r.notes,
            work_date: r.work_date,
            locked: r.locked,
            voided: r.voided,
            created_by: r.created_by,
            created_at: r.created_at,
            updated_at: r.updated_at,
        })
    }
}

#[derive(sqlx::FromRow)]
struct RevisionRow {
    id: Uuid,
    entry_id: Uuid,
    changed_by: Uuid,
    reason: String,
    before_json: String,
    after_json: String,
    at: DateTime<Utc>,
}

impl TryFrom<RevisionRow> for EntryRevision {
    type Error = Error;
    fn try_from(r: RevisionRow) -> Result<Self> {
        Ok(EntryRevision {
            id: r.id,
            entry_id: r.entry_id,
            changed_by: r.changed_by,
            reason: r.reason,
            before: serde_json::from_str(&r.before_json).map_err(Error::internal)?,
            after: serde_json::from_str(&r.after_json).map_err(Error::internal)?,
            at: r.at,
        })
    }
}

fn invalid(field: &str, message: &str) -> Error {
    Error::Validation(vec![FieldError::new(field, message)])
}

fn not_clocked_in() -> Error {
    Error::Conflict("not clocked in".into())
}

/// Clock actions belong to people acting for their own worker record.
fn human_worker(actor: &Actor) -> Result<Uuid> {
    if !actor.is_human() {
        return Err(Error::Forbidden(
            "the time clock is for people, not agent tokens".into(),
        ));
    }
    actor
        .worker_id
        .ok_or_else(|| Error::Forbidden("no worker record is linked to this user".into()))
}

/// Writes to an entry: the worker themself, or `TimeManage`.
fn ensure_write(actor: &Actor, worker_id: Uuid) -> Result<()> {
    if actor.is_self(worker_id) {
        return Ok(());
    }
    actor.require(Permission::TimeManage)
}

/// Reads an entry: the worker themself, or `TimeRead`.
fn ensure_read(actor: &Actor, worker_id: Uuid) -> Result<()> {
    if actor.is_self(worker_id) {
        return Ok(());
    }
    actor.require(Permission::TimeRead)
}

async fn read_conn(store: &Store) -> Result<sqlx::pool::PoolConnection<sqlx::Sqlite>> {
    store.pool.acquire().await.map_err(db_err)
}

/// Scope check for another worker's entries (PLT-2). Self and unscoped actors always pass.
async fn ensure_in_scope(store: &Store, actor: &Actor, worker_id: Uuid) -> Result<()> {
    let mut conn = read_conn(store).await?;
    scopes::require_in_scope(&mut conn, actor, worker_id).await
}

// ---------- lookups ----------

async fn fetch(conn: &mut SqliteConnection, org: Uuid, id: Uuid) -> Result<TimeEntry> {
    let row = sqlx::query_as::<_, EntryRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {COLS} FROM time_entries WHERE organization_id = ? AND id = ?"
    )))
    .bind(org)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)?
    .ok_or(Error::NotFound(ENTITY))?;
    TimeEntry::try_from(row)
}

/// The worker's open entry (clocked in, not voided), if any.
async fn fetch_open(
    conn: &mut SqliteConnection,
    org: Uuid,
    worker_id: Uuid,
) -> Result<Option<TimeEntry>> {
    sqlx::query_as::<_, EntryRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {COLS} FROM time_entries
         WHERE organization_id = ? AND worker_id = ? AND clock_out IS NULL AND voided = 0"
    )))
    .bind(org)
    .bind(worker_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)?
    .map(TimeEntry::try_from)
    .transpose()
}

/// Entries whose work date falls in `[from, to]`, for one worker or the whole organization.
async fn fetch_window(
    conn: &mut SqliteConnection,
    org: Uuid,
    worker_id: Option<Uuid>,
    from: NaiveDate,
    to: NaiveDate,
) -> Result<Vec<TimeEntry>> {
    let rows = sqlx::query_as::<_, EntryRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {COLS} FROM time_entries
         WHERE organization_id = ? AND (? IS NULL OR worker_id = ?)
           AND work_date >= ? AND work_date <= ?
         ORDER BY clock_in, id"
    )))
    .bind(org)
    .bind(worker_id)
    .bind(worker_id)
    .bind(from)
    .bind(to)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;
    rows.into_iter().map(TimeEntry::try_from).collect()
}

/// The worker's home location (outer `None`: no such worker in this organization).
async fn worker_home(
    conn: &mut SqliteConnection,
    org: Uuid,
    worker_id: Uuid,
) -> Result<Option<Option<Uuid>>> {
    sqlx::query_scalar::<_, Option<Uuid>>(
        "SELECT home_location_id FROM workers WHERE organization_id = ? AND id = ?",
    )
    .bind(org)
    .bind(worker_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)
}

/// The time zone for a location, or UTC when there is no location at all. A location that does not
/// exist in the organization is a validation error on `location_id`.
async fn location_zone(
    conn: &mut SqliteConnection,
    org: Uuid,
    location: Option<Uuid>,
) -> Result<String> {
    let Some(id) = location else {
        return Ok("UTC".to_string());
    };
    sqlx::query_scalar::<_, String>(
        "SELECT time_zone FROM work_locations WHERE organization_id = ? AND id = ?",
    )
    .bind(org)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)?
    .ok_or_else(|| invalid("location_id", "does not exist"))
}

async fn require_role(conn: &mut SqliteConnection, org: Uuid, role: Uuid) -> Result<()> {
    let n = sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*) FROM job_roles WHERE organization_id = ? AND id = ?",
    )
    .bind(org)
    .bind(role)
    .fetch_one(&mut *conn)
    .await
    .map_err(db_err)?;
    if n == 0 {
        return Err(invalid("role_id", "does not exist"));
    }
    Ok(())
}

/// Scheduled `(start, end)` for a shift. WP-302 owns `shifts`; if the table or row is missing,
/// the entry is treated as having no shift.
async fn shift_window(
    conn: &mut SqliteConnection,
    org: Uuid,
    shift_id: Option<Uuid>,
) -> Option<(DateTime<Utc>, DateTime<Utc>)> {
    let id = shift_id?;
    sqlx::query_as::<_, (DateTime<Utc>, DateTime<Utc>)>(
        "SELECT starts_at, ends_at FROM shifts WHERE organization_id = ? AND id = ?",
    )
    .bind(org)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .ok()
    .flatten()
}

/// Self-service roles must be on the worker's current compensation agreement: a line for that role,
/// or a default line that covers every role.
async fn require_role_on_agreement(
    store: &Store,
    actor: &Actor,
    worker_id: Uuid,
    role_id: Uuid,
    on: NaiveDate,
) -> Result<()> {
    let agreement = current_agreement(store, actor, worker_id, on).await?;
    let covered = agreement.is_some_and(|a| {
        a.lines
            .iter()
            .any(|l| l.role_id.is_none() || l.role_id == Some(role_id))
    });
    if covered {
        Ok(())
    } else {
        Err(invalid(
            "role_id",
            "is not on the worker's current compensation agreement",
        ))
    }
}

/// Entry plus computed hours and exceptions. `window` holds the worker's neighbouring entries
/// (used for the overlap check).
async fn view_one(
    conn: &mut SqliteConnection,
    org: Uuid,
    e: &TimeEntry,
    window: &[TimeEntry],
    at: DateTime<Utc>,
) -> Result<EntryView> {
    let others: Vec<TimeEntry> = window
        .iter()
        .filter(|o| o.worker_id == e.worker_id && o.id != e.id && !o.voided)
        .cloned()
        .collect();
    let shift = shift_window(conn, org, e.shift_id).await;
    Ok(EntryView {
        entry: e.clone(),
        worked_minutes: worked_minutes(e),
        exceptions: exceptions(e, &others, shift, at),
    })
}

// ---------- writes ----------

async fn insert(tx: &mut Tx, e: &TimeEntry) -> Result<()> {
    let breaks = serde_json::to_string(&e.breaks).map_err(Error::internal)?;
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "INSERT INTO time_entries ({COLS}) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"
    )))
    .bind(e.id)
    .bind(e.organization_id)
    .bind(e.worker_id)
    .bind(e.role_id)
    .bind(e.location_id)
    .bind(e.shift_id)
    .bind(e.clock_in)
    .bind(e.clock_out)
    .bind(breaks)
    .bind(e.source.as_str())
    .bind(&e.notes)
    .bind(e.work_date)
    .bind(e.locked)
    .bind(e.voided)
    .bind(e.created_by)
    .bind(e.created_at)
    .bind(e.updated_at)
    .execute(&mut **tx)
    .await
    .map_err(db_err)?;
    Ok(())
}

async fn save(tx: &mut Tx, e: &TimeEntry) -> Result<()> {
    let breaks = serde_json::to_string(&e.breaks).map_err(Error::internal)?;
    sqlx::query(
        "UPDATE time_entries SET role_id = ?, location_id = ?, shift_id = ?, clock_in = ?, clock_out = ?,
         breaks = ?, notes = ?, work_date = ?, locked = ?, voided = ?, updated_at = ?
         WHERE organization_id = ? AND id = ?",
    )
    .bind(e.role_id)
    .bind(e.location_id)
    .bind(e.shift_id)
    .bind(e.clock_in)
    .bind(e.clock_out)
    .bind(breaks)
    .bind(&e.notes)
    .bind(e.work_date)
    .bind(e.locked)
    .bind(e.voided)
    .bind(e.updated_at)
    .bind(e.organization_id)
    .bind(e.id)
    .execute(&mut **tx)
    .await
    .map_err(db_err)?;
    Ok(())
}

fn updated_payload(e: &TimeEntry) -> serde_json::Value {
    json!({ "id": e.id, "worker_id": e.worker_id, "work_date": e.work_date })
}

/// Compare-and-set inside the transaction: the entry must still be what the caller read and unlocked.
async fn ensure_unchanged(tx: &mut Tx, before: &TimeEntry) -> Result<()> {
    let current = fetch(tx, before.organization_id, before.id).await?;
    if current.locked {
        return Err(Error::Conflict(LOCKED.into()));
    }
    if current != *before {
        return Err(Error::Conflict(
            "time entry changed while you were editing; reload and try again".into(),
        ));
    }
    Ok(())
}

/// Applies a change to an existing entry: CAS check, save, revision, webhook and audit, in one transaction.
async fn commit_change(
    store: &Store,
    actor: &Actor,
    before: &TimeEntry,
    after: TimeEntry,
    reason: &str,
    action: &str,
) -> Result<TimeEntry> {
    let mut tx = store.begin().await?;
    ensure_unchanged(&mut tx, before).await?;
    save(&mut tx, &after).await?;
    let revision_id = new_id();
    sqlx::query(
        "INSERT INTO time_entry_revisions (id, organization_id, entry_id, changed_by, reason, before_json, after_json, at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(revision_id)
    .bind(after.organization_id)
    .bind(after.id)
    .bind(actor.user_id)
    .bind(reason.trim())
    .bind(serde_json::to_string(before).map_err(Error::internal)?)
    .bind(serde_json::to_string(&after).map_err(Error::internal)?)
    .bind(after.updated_at)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    emit(
        &mut tx,
        after.organization_id,
        "time_entry.updated",
        updated_payload(&after),
    )
    .await?;
    audit::record(
        &mut tx,
        actor,
        action,
        ENTITY,
        after.id,
        Some(before),
        Some(&after),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(after)
}

/// Changes the open entry of the signed-in worker in one transaction (clock out, break start/end).
async fn mutate_open(
    store: &Store,
    actor: &Actor,
    action: &str,
    change: impl FnOnce(&mut TimeEntry, DateTime<Utc>) -> Result<()>,
) -> Result<TimeEntry> {
    let worker_id = human_worker(actor)?;
    let org = actor.organization_id;
    let at = now();
    let mut tx = store.begin().await?;
    let mut e = fetch_open(&mut tx, org, worker_id)
        .await?
        .ok_or_else(not_clocked_in)?;
    change(&mut e, at)?;
    e.updated_at = at;
    save(&mut tx, &e).await?;
    emit(&mut tx, org, "time_entry.updated", updated_payload(&e)).await?;
    audit::record(&mut tx, actor, action, ENTITY, e.id, None::<&()>, Some(&e)).await?;
    tx.commit().await.map_err(db_err)?;
    Ok(e)
}

// ---------- self-service clock ----------

/// The signed-in worker's open entry, or `None` when clocked out.
pub async fn current_open_entry(store: &Store, actor: &Actor) -> Result<Option<TimeEntry>> {
    let Some(worker_id) = actor.worker_id else {
        return Ok(None);
    };
    let mut conn = read_conn(store).await?;
    fetch_open(&mut conn, actor.organization_id, worker_id).await
}

/// Starts an entry for the signed-in worker at the given role. Conflict if already clocked in.
pub async fn clock_in(store: &Store, actor: &Actor, input: ClockIn) -> Result<TimeEntry> {
    let worker_id = human_worker(actor)?;
    let org = actor.organization_id;
    let at = now();
    let (location_id, work_date) = {
        let mut conn = read_conn(store).await?;
        require_role(&mut conn, org, input.role_id).await?;
        let home = worker_home(&mut conn, org, worker_id).await?.flatten();
        let location = input.location_id.or(home);
        let zone = location_zone(&mut conn, org, location).await?;
        (location, local_date(at, &zone))
    };
    require_role_on_agreement(store, actor, worker_id, input.role_id, work_date).await?;

    let e = TimeEntry {
        id: new_id(),
        organization_id: org,
        worker_id,
        role_id: input.role_id,
        location_id,
        shift_id: input.shift_id,
        clock_in: at,
        clock_out: None,
        breaks: Vec::new(),
        source: EntrySource::Clock,
        notes: None,
        work_date,
        locked: false,
        voided: false,
        created_by: actor.user_id,
        created_at: at,
        updated_at: at,
    };
    let mut tx = store.begin().await?;
    if fetch_open(&mut tx, org, worker_id).await?.is_some() {
        return Err(Error::Conflict("already clocked in".into()));
    }
    insert(&mut tx, &e).await?;
    emit(&mut tx, org, "time_entry.created", updated_payload(&e)).await?;
    audit::record(
        &mut tx,
        actor,
        "clock_in",
        ENTITY,
        e.id,
        None::<&()>,
        Some(&e),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(e)
}

/// Ends the open entry. Any running break is closed at the same moment.
pub async fn clock_out(store: &Store, actor: &Actor) -> Result<TimeEntry> {
    mutate_open(store, actor, "clock_out", |e, at| {
        for b in e.breaks.iter_mut().filter(|b| b.end.is_none()) {
            b.end = Some(at);
        }
        e.clock_out = Some(at);
        Ok(())
    })
    .await
}

/// Starts a break on the open entry. Conflict if not clocked in or already on a break.
pub async fn start_break(store: &Store, actor: &Actor, paid: bool) -> Result<TimeEntry> {
    mutate_open(store, actor, "break_start", |e, at| {
        if e.breaks.iter().any(|b| b.end.is_none()) {
            return Err(Error::Conflict("already on a break".into()));
        }
        if e.breaks.len() >= MAX_BREAKS {
            return Err(invalid("breaks", "has too many breaks"));
        }
        e.breaks.push(Break {
            start: at,
            end: None,
            paid,
        });
        Ok(())
    })
    .await
}

/// Ends the running break on the open entry. Conflict if not on a break.
pub async fn end_break(store: &Store, actor: &Actor) -> Result<TimeEntry> {
    mutate_open(store, actor, "break_end", |e, at| {
        let running = e
            .breaks
            .iter_mut()
            .rev()
            .find(|b| b.end.is_none())
            .ok_or_else(|| Error::Conflict("not on a break".into()))?;
        running.end = Some(at);
        Ok(())
    })
    .await
}

// ---------- manual entries and corrections (TIME-3) ----------

/// Adds a manual entry. Self-service needs a role on the current agreement. Others need `TimeManage`.
pub async fn create_entry(store: &Store, actor: &Actor, input: NewTimeEntry) -> Result<TimeEntry> {
    ensure_write(actor, input.worker_id)?;
    ensure_in_scope(store, actor, input.worker_id).await?;
    validate_new_time_entry(&input)?;
    let org = actor.organization_id;
    let at = now();
    let (location_id, work_date) = {
        let mut conn = read_conn(store).await?;
        let home = worker_home(&mut conn, org, input.worker_id)
            .await?
            .ok_or_else(|| invalid("worker_id", "does not exist"))?;
        require_role(&mut conn, org, input.role_id).await?;
        let location = input.location_id.or(home);
        let zone = location_zone(&mut conn, org, location).await?;
        (location, local_date(input.clock_in, &zone))
    };
    if actor.is_self(input.worker_id) {
        require_role_on_agreement(store, actor, input.worker_id, input.role_id, work_date).await?;
    }

    let e = TimeEntry {
        id: new_id(),
        organization_id: org,
        worker_id: input.worker_id,
        role_id: input.role_id,
        location_id,
        shift_id: input.shift_id,
        clock_in: input.clock_in,
        clock_out: Some(input.clock_out),
        breaks: input.breaks,
        source: EntrySource::Manual,
        notes: input.notes,
        work_date,
        locked: false,
        voided: false,
        created_by: actor.user_id,
        created_at: at,
        updated_at: at,
    };
    let mut tx = store.begin().await?;
    insert(&mut tx, &e).await?;
    emit(&mut tx, org, "time_entry.created", updated_payload(&e)).await?;
    // The reason for a manual entry is kept in the audit log; revisions only record changes.
    audit::record(
        &mut tx,
        actor,
        "create",
        ENTITY,
        e.id,
        None::<&()>,
        Some(&json!({ "entry": e, "reason": input.reason.trim() })),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(e)
}

/// Edits an entry. `reason` is required and kept in a revision with the full before and after state.
/// Locked or voided entries cannot change (Conflict).
pub async fn update_entry(
    store: &Store,
    actor: &Actor,
    id: Uuid,
    patch: UpdateTimeEntry,
    reason: &str,
) -> Result<TimeEntry> {
    let org = actor.organization_id;
    let before = {
        let mut conn = read_conn(store).await?;
        fetch(&mut conn, org, id).await?
    };
    ensure_write(actor, before.worker_id)?;
    ensure_in_scope(store, actor, before.worker_id).await?;
    validate_update_time_entry(&patch, reason)?;
    if before.locked {
        return Err(Error::Conflict(LOCKED.into()));
    }
    if before.voided {
        return Err(Error::Conflict("time entry is voided".into()));
    }

    let mut after = before.clone();
    if let Some(c) = patch.clock_in {
        after.clock_in = c;
    }
    if let Some(c) = patch.clock_out {
        after.clock_out = c;
    }
    if let Some(b) = patch.breaks {
        after.breaks = b;
    }
    if let Some(r) = patch.role_id {
        after.role_id = r;
    }
    if let Some(l) = patch.location_id {
        after.location_id = l;
    }
    if let Some(s) = patch.shift_id {
        after.shift_id = s;
    }
    if let Some(n) = patch.notes {
        after.notes = n;
    }
    validate_entry_times(after.clock_in, after.clock_out, &after.breaks)?;

    let home_and_zone = {
        let mut conn = read_conn(store).await?;
        if after.role_id != before.role_id {
            require_role(&mut conn, org, after.role_id).await?;
        }
        let home = worker_home(&mut conn, org, before.worker_id)
            .await?
            .flatten();
        let zone = location_zone(&mut conn, org, after.location_id.or(home)).await?;
        local_date(after.clock_in, &zone)
    };
    after.work_date = home_and_zone;
    if actor.is_self(before.worker_id) && after.role_id != before.role_id {
        require_role_on_agreement(
            store,
            actor,
            before.worker_id,
            after.role_id,
            after.work_date,
        )
        .await?;
    }

    after.updated_at = now();
    commit_change(store, actor, &before, after, reason, "update").await
}

/// Voids an entry (kept for history, counts for nothing). `reason` is required.
pub async fn void_entry(store: &Store, actor: &Actor, id: Uuid, reason: &str) -> Result<TimeEntry> {
    let org = actor.organization_id;
    let before = {
        let mut conn = read_conn(store).await?;
        fetch(&mut conn, org, id).await?
    };
    ensure_write(actor, before.worker_id)?;
    ensure_in_scope(store, actor, before.worker_id).await?;
    validate_reason(reason)?;
    if before.locked {
        return Err(Error::Conflict(LOCKED.into()));
    }
    if before.voided {
        return Err(Error::Conflict("time entry is already voided".into()));
    }
    let mut after = before.clone();
    after.voided = true;
    after.updated_at = now();
    commit_change(store, actor, &before, after, reason, "void").await
}

// ---------- reads ----------

/// One entry by id. Self or `TimeRead`.
pub async fn get_entry(store: &Store, actor: &Actor, id: Uuid) -> Result<TimeEntry> {
    let mut conn = read_conn(store).await?;
    let e = fetch(&mut conn, actor.organization_id, id).await?;
    ensure_read(actor, e.worker_id)?;
    scopes::require_in_scope(&mut conn, actor, e.worker_id).await?;
    Ok(e)
}

/// One entry with its hours and exceptions. Self or `TimeRead`.
pub async fn get_entry_view(store: &Store, actor: &Actor, id: Uuid) -> Result<EntryView> {
    let org = actor.organization_id;
    let e = get_entry(store, actor, id).await?;
    let mut conn = read_conn(store).await?;
    let window = fetch_window(
        &mut conn,
        org,
        Some(e.worker_id),
        e.work_date - Duration::days(1),
        e.work_date + Duration::days(1),
    )
    .await?;
    view_one(&mut conn, org, &e, &window, now()).await
}

/// Entries whose work date is in `[from, to]`, with hours and exceptions. For one worker, or the whole
/// organization when `worker_id` is absent (needs `TimeRead`).
pub async fn list_entries(
    store: &Store,
    actor: &Actor,
    worker_id: Option<Uuid>,
    from: NaiveDate,
    to: NaiveDate,
) -> Result<Vec<EntryView>> {
    match worker_id {
        Some(w) => ensure_read(actor, w)?,
        None => actor.require(Permission::TimeRead)?,
    }
    if to < from {
        return Err(invalid("to", "must be on or after from"));
    }
    let org = actor.organization_id;
    let mut conn = read_conn(store).await?;
    // One extra day each side so overlaps across midnight are seen.
    let window = fetch_window(
        &mut conn,
        org,
        worker_id,
        from - Duration::days(1),
        to + Duration::days(1),
    )
    .await?;
    let scope = scopes::worker_scope(&mut conn, actor).await?;
    let at = now();
    let mut views = Vec::new();
    for e in window
        .iter()
        .filter(|e| e.work_date >= from && e.work_date <= to)
        .filter(|e| scopes::allows(&scope, actor, e.worker_id))
    {
        views.push(view_one(&mut conn, org, e, &window, at).await?);
    }
    Ok(views)
}

/// Every revision of an entry, oldest first. Self or `TimeRead`.
pub async fn entry_history(store: &Store, actor: &Actor, id: Uuid) -> Result<Vec<EntryRevision>> {
    let org = actor.organization_id;
    get_entry(store, actor, id).await?;
    let rows = sqlx::query_as::<_, RevisionRow>(
        "SELECT id, entry_id, changed_by, reason, before_json, after_json, at
         FROM time_entry_revisions
         WHERE organization_id = ? AND entry_id = ?
         ORDER BY at, id",
    )
    .bind(org)
    .bind(id)
    .fetch_all(&store.pool)
    .await
    .map_err(db_err)?;
    rows.into_iter().map(EntryRevision::try_from).collect()
}

/// Locks or unlocks entries inside the caller's transaction. Used by timesheet approval (WP-306).
pub async fn set_locked_in_tx(
    tx: &mut Tx,
    organization_id: Uuid,
    entry_ids: &[Uuid],
    locked: bool,
) -> Result<()> {
    for id in entry_ids {
        let done =
            sqlx::query("UPDATE time_entries SET locked = ? WHERE organization_id = ? AND id = ?")
                .bind(locked)
                .bind(organization_id)
                .bind(id)
                .execute(&mut **tx)
                .await
                .map_err(db_err)?;
        if done.rows_affected() != 1 {
            return Err(Error::NotFound(ENTITY));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agreements::create_agreement;
    use crate::organization::{create_legal_employer, create_work_location};
    use crate::roles::create_job_role;
    use crate::testing::{actor_with, setup};
    use crate::users::{NewUser, authenticate, create_token, create_user};
    use crate::workers::create_worker;
    use chrono::TimeZone;
    use hrms_core::agreements::{NewAgreement, PayBasis, PayLineInput};
    use hrms_core::auth::{AccessRole, ActorType};
    use hrms_core::money::Cents;
    use hrms_core::organization::{Address, NewLegalEmployer, NewWorkLocation};
    use hrms_core::roles::{Eeo1Category, NewJobRole, PayBasis as RolePayBasis, WorkerEligibility};
    use hrms_core::workers::{FlsaStatus, NewWorker, WorkerStatus, WorkerType};

    fn at(h: u32, m: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 3, 2, h, m, 0).unwrap()
    }

    fn day() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 3, 2).unwrap()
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
        worker: Uuid,
        role: Uuid,
        other_role: Uuid,
        employee: Actor,
    }

    /// An employer, an Eastern location, a worker with an hourly agreement for `role` only, and a
    /// signed-in employee linked to that worker.
    async fn fixture(store: &Store, owner: &Actor) -> Fixture {
        let employer = create_legal_employer(
            store,
            owner,
            NewLegalEmployer {
                name: "Studio LLC".into(),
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
        let role = job_role(store, owner, "Second Shooter").await;
        let other_role = job_role(store, owner, "Editor").await;
        create_agreement(
            store,
            owner,
            worker.id,
            NewAgreement {
                effective_date: NaiveDate::from_ymd_opt(2026, 1, 1).unwrap(),
                lines: vec![PayLineInput {
                    role_id: Some(role),
                    basis: PayBasis::Hourly,
                    amount: Cents(2500),
                    unit_label: None,
                    commission_bps: None,
                    commission_base: None,
                    draw: None,
                    overtime_eligible: true,
                    description: None,
                }],
                notes: None,
            },
        )
        .await
        .unwrap();
        let employee = worker_actor(store, owner, worker.id, AccessRole::Employee).await;
        Fixture {
            worker: worker.id,
            role,
            other_role,
            employee,
        }
    }

    async fn job_role(store: &Store, owner: &Actor, name: &str) -> Uuid {
        create_job_role(
            store,
            owner,
            NewJobRole {
                name: name.into(),
                description: None,
                default_pay_basis: RolePayBasis::Hourly,
                default_rate: None,
                eligibility: WorkerEligibility::Both,
                workers_comp_code: None,
                eeo1_category: Some(Eeo1Category::Professionals),
                flsa_exempt_eligible: None,
            },
        )
        .await
        .unwrap()
        .id
    }

    /// A user linked to `worker_id` with the given access roles, signed in as a person.
    async fn worker_actor(
        store: &Store,
        owner: &Actor,
        worker_id: Uuid,
        role: AccessRole,
    ) -> Actor {
        let u = create_user(
            store,
            owner,
            NewUser {
                email: format!("{}@test.dev", new_id()),
                display_name: "Worker".into(),
                password: None,
                roles: vec![role],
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

    fn manual(
        f: &Fixture,
        role: Uuid,
        clock_in: DateTime<Utc>,
        clock_out: DateTime<Utc>,
    ) -> NewTimeEntry {
        NewTimeEntry {
            worker_id: f.worker,
            role_id: role,
            location_id: None,
            shift_id: None,
            clock_in,
            clock_out,
            breaks: vec![],
            notes: None,
            reason: "Phone clock was dead".into(),
        }
    }

    fn clock(role: Uuid) -> ClockIn {
        ClockIn {
            role_id: role,
            shift_id: None,
            location_id: None,
        }
    }

    #[tokio::test]
    async fn clock_in_twice_is_a_conflict_and_clock_out_closes_a_break() {
        let (store, owner) = setup().await;
        let f = fixture(&store, &owner).await;
        let e = clock_in(&store, &f.employee, clock(f.role)).await.unwrap();
        assert!(e.clock_out.is_none());
        assert_eq!(e.source, EntrySource::Clock);
        assert!(matches!(
            clock_in(&store, &f.employee, clock(f.role)).await,
            Err(Error::Conflict(_))
        ));
        assert_eq!(
            current_open_entry(&store, &f.employee)
                .await
                .unwrap()
                .map(|x| x.id),
            Some(e.id)
        );

        start_break(&store, &f.employee, false).await.unwrap();
        assert!(matches!(
            start_break(&store, &f.employee, true).await,
            Err(Error::Conflict(_))
        ));
        let out = clock_out(&store, &f.employee).await.unwrap();
        assert!(out.clock_out.is_some());
        assert!(
            out.breaks[0].end.is_some(),
            "clock out closes the running break"
        );
        assert!(
            current_open_entry(&store, &f.employee)
                .await
                .unwrap()
                .is_none()
        );
        assert!(matches!(
            clock_out(&store, &f.employee).await,
            Err(Error::Conflict(_))
        ));
    }

    #[tokio::test]
    async fn break_needs_an_open_entry_and_end_needs_a_break() {
        let (store, owner) = setup().await;
        let f = fixture(&store, &owner).await;
        assert!(matches!(
            start_break(&store, &f.employee, false).await,
            Err(Error::Conflict(_))
        ));
        clock_in(&store, &f.employee, clock(f.role)).await.unwrap();
        assert!(matches!(
            end_break(&store, &f.employee).await,
            Err(Error::Conflict(_))
        ));
        start_break(&store, &f.employee, true).await.unwrap();
        let e = end_break(&store, &f.employee).await.unwrap();
        assert!(e.breaks[0].paid && e.breaks[0].end.is_some());
    }

    #[tokio::test]
    async fn clock_in_role_must_be_on_agreement() {
        let (store, owner) = setup().await;
        let f = fixture(&store, &owner).await;
        let err = clock_in(&store, &f.employee, clock(f.other_role))
            .await
            .unwrap_err();
        let Error::Validation(errs) = err else {
            panic!("role outside the agreement must be a validation error")
        };
        assert_eq!(errs[0].field, "role_id");
        assert!(
            current_open_entry(&store, &f.employee)
                .await
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test]
    async fn agent_token_cannot_clock() {
        let (store, owner) = setup().await;
        let f = fixture(&store, &owner).await;
        let agent = {
            let u = create_user(
                &store,
                &owner,
                NewUser {
                    email: format!("{}@test.dev", new_id()),
                    display_name: "Bot".into(),
                    password: None,
                    roles: vec![AccessRole::Employee],
                    worker_id: None,
                },
            )
            .await
            .unwrap();
            let t = create_token(&store, &owner, u.id, "bot", ActorType::Agent)
                .await
                .unwrap();
            authenticate(&store, &t).await.unwrap()
        };
        assert!(matches!(
            clock_in(&store, &agent, clock(f.role)).await,
            Err(Error::Forbidden(_))
        ));
    }

    #[tokio::test]
    async fn manual_entry_needs_reason_and_a_valid_role_for_self() {
        let (store, owner) = setup().await;
        let f = fixture(&store, &owner).await;
        let mut no_reason = manual(&f, f.role, at(9, 0), at(17, 0));
        no_reason.reason = " ".into();
        assert!(matches!(
            create_entry(&store, &f.employee, no_reason).await,
            Err(Error::Validation(_))
        ));
        assert!(matches!(
            create_entry(
                &store,
                &f.employee,
                manual(&f, f.other_role, at(9, 0), at(17, 0))
            )
            .await,
            Err(Error::Validation(_))
        ));
        let e = create_entry(&store, &f.employee, manual(&f, f.role, at(9, 0), at(17, 0)))
            .await
            .unwrap();
        assert_eq!(e.source, EntrySource::Manual);
        assert_eq!(e.work_date, day());
    }

    #[tokio::test]
    async fn edit_without_reason_is_rejected_and_revisions_are_kept() {
        let (store, owner) = setup().await;
        let f = fixture(&store, &owner).await;
        let e = create_entry(&store, &f.employee, manual(&f, f.role, at(9, 0), at(17, 0)))
            .await
            .unwrap();
        let patch = || UpdateTimeEntry {
            clock_out: Some(Some(at(18, 0))),
            ..Default::default()
        };
        assert!(matches!(
            update_entry(&store, &f.employee, e.id, patch(), "").await,
            Err(Error::Validation(_))
        ));
        let u = update_entry(
            &store,
            &f.employee,
            e.id,
            patch(),
            "Stayed late for a client",
        )
        .await
        .unwrap();
        assert_eq!(u.clock_out, Some(at(18, 0)));

        let history = entry_history(&store, &f.employee, e.id).await.unwrap();
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].before.clock_out, Some(at(17, 0)));
        assert_eq!(history[0].after.clock_out, Some(at(18, 0)));
        assert_eq!(history[0].reason, "Stayed late for a client");
        assert_eq!(history[0].changed_by, f.employee.user_id);
    }

    #[tokio::test]
    async fn locked_entries_cannot_change_or_void() {
        let (store, owner) = setup().await;
        let f = fixture(&store, &owner).await;
        let e = create_entry(&store, &f.employee, manual(&f, f.role, at(9, 0), at(17, 0)))
            .await
            .unwrap();
        let mut tx = store.begin().await.unwrap();
        set_locked_in_tx(&mut tx, e.organization_id, &[e.id], true)
            .await
            .unwrap();
        tx.commit().await.unwrap();

        let patch = UpdateTimeEntry {
            notes: Some(Some("x".into())),
            ..Default::default()
        };
        assert!(matches!(
            update_entry(&store, &owner, e.id, patch, "fix").await,
            Err(Error::Conflict(_))
        ));
        assert!(matches!(
            void_entry(&store, &owner, e.id, "fix").await,
            Err(Error::Conflict(_))
        ));
    }

    #[tokio::test]
    async fn void_keeps_the_entry_and_frees_the_open_slot() {
        let (store, owner) = setup().await;
        let f = fixture(&store, &owner).await;
        let open = clock_in(&store, &f.employee, clock(f.role)).await.unwrap();
        let v = void_entry(&store, &owner, open.id, "Duplicate punch")
            .await
            .unwrap();
        assert!(v.voided);
        assert!(
            current_open_entry(&store, &f.employee)
                .await
                .unwrap()
                .is_none()
        );
        assert!(matches!(
            void_entry(&store, &owner, open.id, "again").await,
            Err(Error::Conflict(_))
        ));
        assert!(clock_in(&store, &f.employee, clock(f.role)).await.is_ok());
    }

    #[tokio::test]
    async fn list_computes_hours_and_exceptions() {
        let (store, owner) = setup().await;
        let f = fixture(&store, &owner).await;
        let mut first = manual(&f, f.role, at(9, 0), at(12, 0));
        first.breaks = vec![Break {
            start: at(10, 0),
            end: Some(at(10, 30)),
            paid: false,
        }];
        create_entry(&store, &owner, first).await.unwrap();
        create_entry(&store, &owner, manual(&f, f.role, at(11, 0), at(13, 0)))
            .await
            .unwrap();

        let views = list_entries(&store, &owner, Some(f.worker), day(), day())
            .await
            .unwrap();
        assert_eq!(views.len(), 2);
        assert_eq!(views[0].worked_minutes, Some(hrms_core::time::Minutes(150)));
        assert!(views[0].exceptions.contains(&Exception::Overlap));
        assert!(views[1].exceptions.contains(&Exception::Overlap));
        assert!(views[0].exceptions.contains(&Exception::Unscheduled));

        let mine = list_entries(&store, &f.employee, Some(f.worker), day(), day())
            .await
            .unwrap();
        assert_eq!(mine.len(), 2);
        assert!(
            list_entries(&store, &f.employee, None, day(), day())
                .await
                .is_err()
        );
        assert!(matches!(
            list_entries(
                &store,
                &f.employee,
                Some(f.worker),
                day(),
                day() - Duration::days(1)
            )
            .await,
            Err(Error::Validation(_))
        ));
    }

    #[tokio::test]
    async fn permissions_and_other_organizations() {
        let (store, owner) = setup().await;
        let f = fixture(&store, &owner).await;
        let e = create_entry(&store, &f.employee, manual(&f, f.role, at(9, 0), at(17, 0)))
            .await
            .unwrap();

        // Another employee cannot read or edit this worker's entries.
        let other_worker = create_worker(
            &store,
            &owner,
            NewWorker {
                legal_first_name: "Grace".into(),
                legal_middle_name: None,
                legal_last_name: "Hopper".into(),
                preferred_name: None,
                email: None,
                phone: None,
                address: None,
                custom_fields: Default::default(),
                worker_type: WorkerType::Employee,
                status: WorkerStatus::Candidate,
                legal_employer_id: owner_employer(&store, &owner).await,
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
        .unwrap();
        let stranger = worker_actor(&store, &owner, other_worker.id, AccessRole::Employee).await;
        assert!(matches!(
            get_entry(&store, &stranger, e.id).await,
            Err(Error::Forbidden(_))
        ));
        let patch = UpdateTimeEntry {
            notes: Some(Some("x".into())),
            ..Default::default()
        };
        assert!(matches!(
            update_entry(&store, &stranger, e.id, patch, "fix").await,
            Err(Error::Forbidden(_))
        ));

        // A manager with TimeManage can correct it; HR can read it.
        let manager = actor_with(&store, &owner, &[AccessRole::Manager]).await;
        // Scoped to the employer of the worker whose entry this is.
        crate::scopes::add_user_scope(
            &store,
            &owner,
            manager.user_id,
            hrms_core::scopes::NewUserScope {
                kind: hrms_core::scopes::ScopeKind::LegalEmployer,
                ref_id: owner_employer(&store, &owner).await,
            },
        )
        .await
        .unwrap();
        assert!(get_entry(&store, &manager, e.id).await.is_ok());
        let patch = UpdateTimeEntry {
            notes: Some(Some("approved by manager".into())),
            ..Default::default()
        };
        assert!(
            update_entry(&store, &manager, e.id, patch, "Confirmed with worker")
                .await
                .is_ok()
        );
    }

    async fn owner_employer(store: &Store, owner: &Actor) -> Uuid {
        crate::organization::list_legal_employers(store, owner)
            .await
            .unwrap()[0]
            .id
    }

    #[tokio::test]
    async fn other_organizations_are_invisible() {
        let (store, owner) = setup().await;
        let f = fixture(&store, &owner).await;
        let e = create_entry(&store, &f.employee, manual(&f, f.role, at(9, 0), at(17, 0)))
            .await
            .unwrap();
        let other = Actor {
            organization_id: new_id(),
            ..owner.clone()
        };
        assert!(matches!(
            get_entry(&store, &other, e.id).await,
            Err(Error::NotFound(_))
        ));
        assert!(
            list_entries(&store, &other, None, day(), day())
                .await
                .unwrap()
                .is_empty()
        );
    }
}
