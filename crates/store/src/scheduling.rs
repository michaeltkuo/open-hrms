//! Events, shifts and assignments (WP-302). Shape follows the reference slice (`organization.rs`).
//! Read paths use a pooled connection. Write paths run in one transaction that also writes the audit
//! entry and, for `shift.published` and `shift.assigned`, the webhook event.
//! Assignments run the conflict and minor-worker checks (WP-304, `conflicts::check_assignment`) before writing.
use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Duration, NaiveDate, NaiveTime, Utc};
use hrms_core::auth::{Actor, Permission};
use hrms_core::conflicts::ConflictWarning;
use hrms_core::custom_fields::{CustomEntity, merge_values, validate_patch, validate_values};
use hrms_core::ids::new_id;
use hrms_core::notifications::NewNotification;
use hrms_core::scheduling::*;
use hrms_core::time::local_date;
use hrms_core::workers::WorkerStatus;
use hrms_core::{Error, FieldError, Result};
use serde_json::json;
use sqlx::SqliteConnection;
use uuid::Uuid;

use crate::Store;
use crate::agreements::current_agreement;
use crate::audit;
use crate::conflicts;
use crate::crypto::Crypto;
use crate::custom_fields::active_defs_for;
use crate::db::{Tx, db_err, now};
use crate::notifications::notify;
use crate::scopes;
use crate::webhooks::emit;

const EVENT: &str = "event";
const SHIFT: &str = "shift";
const ASSIGNMENT: &str = "shift_assignment";

/// Link used in worker notifications (the worker portal's shift list).
const MY_SHIFTS_LINK: &str = "/me/shifts";

// ---------- rows ----------

#[derive(sqlx::FromRow)]
struct EventRow {
    id: Uuid,
    organization_id: Uuid,
    name: String,
    location_id: Option<Uuid>,
    starts_on: NaiveDate,
    ends_on: NaiveDate,
    notes: Option<String>,
    custom_fields: String,
    status: String,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl TryFrom<EventRow> for Event {
    type Error = Error;

    fn try_from(r: EventRow) -> Result<Self> {
        let bad = |col: &str, v: &str| Error::internal(format!("events.{col} has bad value {v:?}"));
        Ok(Event {
            id: r.id,
            organization_id: r.organization_id,
            name: r.name,
            location_id: r.location_id,
            starts_on: r.starts_on,
            ends_on: r.ends_on,
            notes: r.notes,
            custom_fields: serde_json::from_str(&r.custom_fields).map_err(Error::internal)?,
            status: EventStatus::parse(&r.status).ok_or_else(|| bad("status", &r.status))?,
            created_at: r.created_at,
            updated_at: r.updated_at,
        })
    }
}

#[derive(sqlx::FromRow)]
struct ShiftRow {
    id: Uuid,
    organization_id: Uuid,
    event_id: Option<Uuid>,
    location_id: Uuid,
    role_id: Uuid,
    starts_at: DateTime<Utc>,
    ends_at: DateTime<Utc>,
    unpaid_break_minutes: i64,
    headcount: i32,
    fill_method: String,
    pay_override: Option<String>,
    notes: Option<String>,
    status: String,
    published_at: Option<DateTime<Utc>>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl TryFrom<ShiftRow> for Shift {
    type Error = Error;

    fn try_from(r: ShiftRow) -> Result<Self> {
        let bad = |col: &str, v: &str| Error::internal(format!("shifts.{col} has bad value {v:?}"));
        Ok(Shift {
            id: r.id,
            organization_id: r.organization_id,
            event_id: r.event_id,
            location_id: r.location_id,
            role_id: r.role_id,
            starts_at: r.starts_at,
            ends_at: r.ends_at,
            unpaid_break_minutes: r.unpaid_break_minutes,
            headcount: r.headcount,
            fill_method: FillMethod::parse(&r.fill_method)
                .ok_or_else(|| bad("fill_method", &r.fill_method))?,
            pay_override: r
                .pay_override
                .as_deref()
                .map(serde_json::from_str)
                .transpose()
                .map_err(Error::internal)?,
            notes: r.notes,
            status: ShiftStatus::parse(&r.status).ok_or_else(|| bad("status", &r.status))?,
            published_at: r.published_at,
            created_at: r.created_at,
            updated_at: r.updated_at,
        })
    }
}

#[derive(sqlx::FromRow)]
struct AssignmentRow {
    id: Uuid,
    organization_id: Uuid,
    shift_id: Uuid,
    worker_id: Uuid,
    status: String,
    assigned_by: Uuid,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl TryFrom<AssignmentRow> for Assignment {
    type Error = Error;

    fn try_from(r: AssignmentRow) -> Result<Self> {
        Ok(Assignment {
            id: r.id,
            organization_id: r.organization_id,
            shift_id: r.shift_id,
            worker_id: r.worker_id,
            status: AssignmentStatus::parse(&r.status).ok_or_else(|| {
                Error::internal(format!(
                    "shift_assignments.status has bad value {:?}",
                    r.status
                ))
            })?,
            assigned_by: r.assigned_by,
            created_at: r.created_at,
            updated_at: r.updated_at,
        })
    }
}

const EVENT_COLS: &str = "id, organization_id, name, location_id, starts_on, ends_on, notes, custom_fields, status, created_at, updated_at";
const SHIFT_COLS: &str = "id, organization_id, event_id, location_id, role_id, starts_at, ends_at, unpaid_break_minutes, headcount, fill_method, pay_override, notes, status, published_at, created_at, updated_at";
const ASSIGN_COLS: &str =
    "id, organization_id, shift_id, worker_id, status, assigned_by, created_at, updated_at";

// ---------- helpers ----------

fn field_error(field: &str, message: &str) -> Error {
    Error::Validation(vec![FieldError::new(field, message)])
}

/// Work-date range: `to` must not be before `from`.
fn check_range(from: Option<NaiveDate>, to: Option<NaiveDate>) -> Result<()> {
    match (from, to) {
        (Some(f), Some(t)) if t < f => Err(field_error("to", "must be on or after from")),
        _ => Ok(()),
    }
}

/// UTC bounds that contain every instant whose work date (in any US zone) falls in `[from, to]`.
fn window(
    from: Option<NaiveDate>,
    to: Option<NaiveDate>,
) -> (Option<DateTime<Utc>>, Option<DateTime<Utc>>) {
    let lower = from.map(|d| (d - Duration::days(1)).and_time(NaiveTime::MIN).and_utc());
    let upper = to.map(|d| (d + Duration::days(2)).and_time(NaiveTime::MIN).and_utc());
    (lower, upper)
}

async fn zones(conn: &mut SqliteConnection, org: Uuid) -> Result<HashMap<Uuid, String>> {
    let rows: Vec<(Uuid, String)> =
        sqlx::query_as("SELECT id, time_zone FROM work_locations WHERE organization_id = ?")
            .bind(org)
            .fetch_all(&mut *conn)
            .await
            .map_err(db_err)?;
    Ok(rows.into_iter().collect())
}

/// Keeps shifts whose work date in their location's time zone lies within `[from, to]`.
fn keep_work_dates(
    shifts: &mut Vec<Shift>,
    zones: &HashMap<Uuid, String>,
    from: Option<NaiveDate>,
    to: Option<NaiveDate>,
) {
    shifts.retain(|s| {
        let tz = zones.get(&s.location_id).map_or("UTC", String::as_str);
        let day = local_date(s.starts_at, tz);
        from.is_none_or(|f| day >= f) && to.is_none_or(|t| day <= t)
    });
}

async fn load_event(conn: &mut SqliteConnection, org: Uuid, id: Uuid) -> Result<Event> {
    sqlx::query_as::<_, EventRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {EVENT_COLS} FROM events WHERE organization_id = ? AND id = ?"
    )))
    .bind(org)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)?
    .ok_or(Error::NotFound(EVENT))?
    .try_into()
}

async fn fetch_event(store: &Store, org: Uuid, id: Uuid) -> Result<Event> {
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    load_event(&mut conn, org, id).await
}

/// Loads one shift in the given organization. Works on a pooled connection or inside a transaction.
pub async fn load_shift(conn: &mut SqliteConnection, org: Uuid, id: Uuid) -> Result<Shift> {
    sqlx::query_as::<_, ShiftRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {SHIFT_COLS} FROM shifts WHERE organization_id = ? AND id = ?"
    )))
    .bind(org)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)?
    .ok_or(Error::NotFound(SHIFT))?
    .try_into()
}

async fn fetch_shift(store: &Store, org: Uuid, id: Uuid) -> Result<Shift> {
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    load_shift(&mut conn, org, id).await
}

/// Assignments with status `assigned` on a shift, oldest first.
async fn assigned_for(
    conn: &mut SqliteConnection,
    org: Uuid,
    shift_id: Uuid,
) -> Result<Vec<Assignment>> {
    sqlx::query_as::<_, AssignmentRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {ASSIGN_COLS} FROM shift_assignments
         WHERE organization_id = ? AND shift_id = ? AND status = 'assigned' ORDER BY created_at, id"
    )))
    .bind(org)
    .bind(shift_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?
    .into_iter()
    .map(Assignment::try_from)
    .collect()
}

async fn assigned_worker_ids(
    conn: &mut SqliteConnection,
    org: Uuid,
    shift_id: Uuid,
) -> Result<Vec<Uuid>> {
    Ok(assigned_for(conn, org, shift_id)
        .await?
        .into_iter()
        .map(|a| a.worker_id)
        .collect())
}

async fn find_assignment(
    conn: &mut SqliteConnection,
    org: Uuid,
    shift_id: Uuid,
    worker_id: Uuid,
) -> Result<Option<Assignment>> {
    sqlx::query_as::<_, AssignmentRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {ASSIGN_COLS} FROM shift_assignments
         WHERE organization_id = ? AND shift_id = ? AND worker_id = ?"
    )))
    .bind(org)
    .bind(shift_id)
    .bind(worker_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)?
    .map(Assignment::try_from)
    .transpose()
}

async fn shift_view(conn: &mut SqliteConnection, org: Uuid, shift: Shift) -> Result<ShiftView> {
    let assigned = assigned_for(conn, org, shift.id).await?;
    let open = open_slots(shift.headcount, assigned.len());
    Ok(ShiftView {
        shift,
        assigned,
        open_slots: open,
    })
}

/// Cross-entity check: the location exists in this organization and is active.
async fn check_location(
    conn: &mut SqliteConnection,
    org: Uuid,
    id: Uuid,
    field: &str,
) -> Result<()> {
    let row: Option<(bool,)> =
        sqlx::query_as("SELECT active FROM work_locations WHERE organization_id = ? AND id = ?")
            .bind(org)
            .bind(id)
            .fetch_optional(&mut *conn)
            .await
            .map_err(db_err)?;
    match row {
        None => Err(field_error(field, "does not exist")),
        Some((false,)) => Err(field_error(field, "is inactive")),
        Some((true,)) => Ok(()),
    }
}

/// Cross-entity check: the job role exists in this organization and is active.
async fn check_role(conn: &mut SqliteConnection, org: Uuid, id: Uuid, field: &str) -> Result<()> {
    let row: Option<(bool,)> =
        sqlx::query_as("SELECT active FROM job_roles WHERE organization_id = ? AND id = ?")
            .bind(org)
            .bind(id)
            .fetch_optional(&mut *conn)
            .await
            .map_err(db_err)?;
    match row {
        None => Err(field_error(field, "does not exist")),
        Some((false,)) => Err(field_error(field, "is inactive")),
        Some((true,)) => Ok(()),
    }
}

/// Cross-entity check: the event exists in this organization.
async fn check_event(conn: &mut SqliteConnection, org: Uuid, id: Uuid, field: &str) -> Result<()> {
    let row: Option<(Uuid,)> =
        sqlx::query_as("SELECT id FROM events WHERE organization_id = ? AND id = ?")
            .bind(org)
            .bind(id)
            .fetch_optional(&mut *conn)
            .await
            .map_err(db_err)?;
    row.map(|_| ())
        .ok_or_else(|| field_error(field, "does not exist"))
}

/// Cross-entity check: the worker exists and is active or onboarding (not candidate, inactive or terminated).
async fn check_worker(conn: &mut SqliteConnection, org: Uuid, id: Uuid) -> Result<()> {
    let row: Option<(String,)> =
        sqlx::query_as("SELECT status FROM workers WHERE organization_id = ? AND id = ?")
            .bind(org)
            .bind(id)
            .fetch_optional(&mut *conn)
            .await
            .map_err(db_err)?;
    match row {
        None => Err(field_error("worker_id", "does not exist")),
        Some((status,)) => {
            if WorkerStatus::parse(&status).is_some_and(can_be_scheduled) {
                Ok(())
            } else {
                Err(field_error(
                    "worker_id",
                    "must be an active or onboarding worker",
                ))
            }
        }
    }
}

/// Active user accounts linked to a worker.
async fn worker_user_ids(
    conn: &mut SqliteConnection,
    org: Uuid,
    worker_id: Uuid,
) -> Result<Vec<Uuid>> {
    let rows: Vec<(Uuid,)> = sqlx::query_as(
        "SELECT id FROM users WHERE organization_id = ? AND worker_id = ? AND active = 1",
    )
    .bind(org)
    .bind(worker_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;
    Ok(rows.into_iter().map(|r| r.0).collect())
}

/// In-app notification to every worker's linked user account (no email).
async fn notify_workers(
    tx: &mut Tx,
    org: Uuid,
    worker_ids: &[Uuid],
    kind: &str,
    title: &str,
    body: &str,
) -> Result<()> {
    for worker_id in worker_ids {
        for user_id in worker_user_ids(tx, org, *worker_id).await? {
            notify(
                tx,
                NewNotification {
                    organization_id: org,
                    user_id: Some(user_id),
                    email_to: None,
                    kind: kind.into(),
                    title: title.into(),
                    body: body.into(),
                    link: Some(MY_SHIFTS_LINK.into()),
                },
            )
            .await?;
        }
    }
    Ok(())
}

fn unique(mut ids: Vec<Uuid>) -> Vec<Uuid> {
    ids.sort();
    ids.dedup();
    ids
}

async fn insert_event(tx: &mut Tx, e: &Event) -> Result<()> {
    let custom = serde_json::to_string(&e.custom_fields).map_err(Error::internal)?;
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "INSERT INTO events ({EVENT_COLS}) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"
    )))
    .bind(e.id)
    .bind(e.organization_id)
    .bind(&e.name)
    .bind(e.location_id)
    .bind(e.starts_on)
    .bind(e.ends_on)
    .bind(&e.notes)
    .bind(custom)
    .bind(e.status.as_str())
    .bind(e.created_at)
    .bind(e.updated_at)
    .execute(&mut **tx)
    .await
    .map_err(db_err)?;
    Ok(())
}

async fn write_event(tx: &mut Tx, e: &Event) -> Result<()> {
    let custom = serde_json::to_string(&e.custom_fields).map_err(Error::internal)?;
    sqlx::query(
        "UPDATE events SET name = ?, location_id = ?, starts_on = ?, ends_on = ?, notes = ?,
         custom_fields = ?, status = ?, updated_at = ? WHERE organization_id = ? AND id = ?",
    )
    .bind(&e.name)
    .bind(e.location_id)
    .bind(e.starts_on)
    .bind(e.ends_on)
    .bind(&e.notes)
    .bind(custom)
    .bind(e.status.as_str())
    .bind(e.updated_at)
    .bind(e.organization_id)
    .bind(e.id)
    .execute(&mut **tx)
    .await
    .map_err(db_err)?;
    Ok(())
}

fn pay_override_json(s: &Shift) -> Result<Option<String>> {
    s.pay_override
        .as_ref()
        .map(serde_json::to_string)
        .transpose()
        .map_err(Error::internal)
}

async fn insert_shift(tx: &mut Tx, s: &Shift) -> Result<()> {
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "INSERT INTO shifts ({SHIFT_COLS}) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"
    )))
    .bind(s.id)
    .bind(s.organization_id)
    .bind(s.event_id)
    .bind(s.location_id)
    .bind(s.role_id)
    .bind(s.starts_at)
    .bind(s.ends_at)
    .bind(s.unpaid_break_minutes)
    .bind(s.headcount)
    .bind(s.fill_method.as_str())
    .bind(pay_override_json(s)?)
    .bind(&s.notes)
    .bind(s.status.as_str())
    .bind(s.published_at)
    .bind(s.created_at)
    .bind(s.updated_at)
    .execute(&mut **tx)
    .await
    .map_err(db_err)?;
    Ok(())
}

async fn write_shift(tx: &mut Tx, s: &Shift) -> Result<()> {
    sqlx::query(
        "UPDATE shifts SET event_id = ?, location_id = ?, role_id = ?, starts_at = ?, ends_at = ?,
         unpaid_break_minutes = ?, headcount = ?, fill_method = ?, pay_override = ?, notes = ?,
         status = ?, published_at = ?, updated_at = ? WHERE organization_id = ? AND id = ?",
    )
    .bind(s.event_id)
    .bind(s.location_id)
    .bind(s.role_id)
    .bind(s.starts_at)
    .bind(s.ends_at)
    .bind(s.unpaid_break_minutes)
    .bind(s.headcount)
    .bind(s.fill_method.as_str())
    .bind(pay_override_json(s)?)
    .bind(&s.notes)
    .bind(s.status.as_str())
    .bind(s.published_at)
    .bind(s.updated_at)
    .bind(s.organization_id)
    .bind(s.id)
    .execute(&mut **tx)
    .await
    .map_err(db_err)?;
    Ok(())
}

async fn insert_assignment(tx: &mut Tx, a: &Assignment) -> Result<()> {
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "INSERT INTO shift_assignments ({ASSIGN_COLS}) VALUES (?, ?, ?, ?, ?, ?, ?, ?)"
    )))
    .bind(a.id)
    .bind(a.organization_id)
    .bind(a.shift_id)
    .bind(a.worker_id)
    .bind(a.status.as_str())
    .bind(a.assigned_by)
    .bind(a.created_at)
    .bind(a.updated_at)
    .execute(&mut **tx)
    .await
    .map_err(db_err)?;
    Ok(())
}

async fn write_assignment(tx: &mut Tx, a: &Assignment) -> Result<()> {
    sqlx::query(
        "UPDATE shift_assignments SET status = ?, assigned_by = ?, updated_at = ?
         WHERE organization_id = ? AND id = ?",
    )
    .bind(a.status.as_str())
    .bind(a.assigned_by)
    .bind(a.updated_at)
    .bind(a.organization_id)
    .bind(a.id)
    .execute(&mut **tx)
    .await
    .map_err(db_err)?;
    Ok(())
}

/// Cancels one shift inside the caller's transaction and audits it. Returns the cancelled shift and,
/// when it was published, the workers to notify.
async fn cancel_shift_row(
    tx: &mut Tx,
    actor: &Actor,
    shift: &Shift,
    t: DateTime<Utc>,
) -> Result<(Shift, Vec<Uuid>)> {
    let org = actor.organization_id;
    let to_notify = if shift.status == ShiftStatus::Published {
        assigned_worker_ids(tx, org, shift.id).await?
    } else {
        Vec::new()
    };
    let mut after = shift.clone();
    after.status = ShiftStatus::Cancelled;
    after.updated_at = t;
    write_shift(tx, &after).await?;
    audit::record(
        tx,
        actor,
        "cancel",
        SHIFT,
        shift.id,
        Some(shift),
        Some(&after),
    )
    .await?;
    Ok((after, to_notify))
}

// ---------- events ----------

/// Creates an event in `draft`. Location, when set, must be active. Custom fields follow the event definitions.
pub async fn create_event(store: &Store, actor: &Actor, input: NewEvent) -> Result<Event> {
    actor.require(Permission::SchedulesWrite)?;
    validate_new_event(&input)?;
    let org = actor.organization_id;
    let defs = active_defs_for(store, org, CustomEntity::Event).await?;
    validate_values(&defs, &input.custom_fields)?;
    let mut tx = store.begin().await?;
    if let Some(loc) = input.location_id {
        check_location(&mut tx, org, loc, "location_id").await?;
    }
    let t = now();
    let e = Event {
        id: new_id(),
        organization_id: org,
        name: input.name.trim().to_string(),
        location_id: input.location_id,
        starts_on: input.starts_on,
        ends_on: input.ends_on,
        notes: input.notes,
        custom_fields: input.custom_fields,
        status: EventStatus::Draft,
        created_at: t,
        updated_at: t,
    };
    insert_event(&mut tx, &e).await?;
    audit::record(&mut tx, actor, "create", EVENT, e.id, None::<&()>, Some(&e)).await?;
    tx.commit().await.map_err(db_err)?;
    Ok(e)
}

pub async fn get_event(store: &Store, actor: &Actor, id: Uuid) -> Result<Event> {
    actor.require(Permission::SchedulesRead)?;
    fetch_event(store, actor.organization_id, id).await
}

/// Events whose date range overlaps `[from, to]`. Either bound may be absent.
pub async fn list_events(
    store: &Store,
    actor: &Actor,
    from: Option<NaiveDate>,
    to: Option<NaiveDate>,
) -> Result<Vec<Event>> {
    actor.require(Permission::SchedulesRead)?;
    check_range(from, to)?;
    let rows = sqlx::query_as::<_, EventRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {EVENT_COLS} FROM events WHERE organization_id = ?
         AND (? IS NULL OR ends_on >= ?) AND (? IS NULL OR starts_on <= ?)
         ORDER BY starts_on, id"
    )))
    .bind(actor.organization_id)
    .bind(from)
    .bind(from)
    .bind(to)
    .bind(to)
    .fetch_all(&store.pool)
    .await
    .map_err(db_err)?;
    rows.into_iter().map(Event::try_from).collect()
}

/// Changes an event. Cancelled events cannot change. The merged dates and name are re-checked.
pub async fn update_event(
    store: &Store,
    actor: &Actor,
    id: Uuid,
    input: UpdateEvent,
) -> Result<Event> {
    actor.require(Permission::SchedulesWrite)?;
    validate_update_event(&input)?;
    let org = actor.organization_id;
    let before = fetch_event(store, org, id).await?;
    if before.status == EventStatus::Cancelled {
        return Err(Error::Conflict("event is cancelled".into()));
    }
    let defs = active_defs_for(store, org, CustomEntity::Event).await?;
    let mut after = before.clone();
    if let Some(name) = input.name {
        after.name = name.trim().to_string();
    }
    if let Some(loc) = input.location_id {
        after.location_id = loc;
    }
    if let Some(d) = input.starts_on {
        after.starts_on = d;
    }
    if let Some(d) = input.ends_on {
        after.ends_on = d;
    }
    if let Some(notes) = input.notes {
        after.notes = notes;
    }
    if let Some(status) = input.status {
        after.status = status;
    }
    if let Some(patch) = &input.custom_fields {
        validate_patch(&defs, &before.custom_fields, patch)?;
        after.custom_fields = merge_values(&before.custom_fields, patch);
    }
    validate_event_fields(
        &after.name,
        after.starts_on,
        after.ends_on,
        after.notes.as_deref(),
    )?;
    after.updated_at = now();
    let mut tx = store.begin().await?;
    if let Some(Some(loc)) = input.location_id {
        check_location(&mut tx, org, loc, "location_id").await?;
    }
    write_event(&mut tx, &after).await?;
    audit::record(
        &mut tx,
        actor,
        "update",
        EVENT,
        id,
        Some(&before),
        Some(&after),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(after)
}

/// Cancels an event and every shift under it that is not already cancelled. Workers assigned to
/// published shifts are notified.
pub async fn cancel_event(store: &Store, actor: &Actor, id: Uuid) -> Result<Event> {
    actor.require(Permission::SchedulesWrite)?;
    let org = actor.organization_id;
    let before = fetch_event(store, org, id).await?;
    if before.status == EventStatus::Cancelled {
        return Err(Error::Conflict("event is already cancelled".into()));
    }
    let t = now();
    let mut after = before.clone();
    after.status = EventStatus::Cancelled;
    after.updated_at = t;
    let mut tx = store.begin().await?;
    write_event(&mut tx, &after).await?;
    audit::record(
        &mut tx,
        actor,
        "cancel",
        EVENT,
        id,
        Some(&before),
        Some(&after),
    )
    .await?;
    let shift_ids: Vec<(Uuid,)> = sqlx::query_as(
        "SELECT id FROM shifts WHERE organization_id = ? AND event_id = ? AND status != 'cancelled'
         ORDER BY starts_at, id",
    )
    .bind(org)
    .bind(id)
    .fetch_all(&mut *tx)
    .await
    .map_err(db_err)?;
    let mut to_notify = Vec::new();
    for (shift_id,) in shift_ids {
        let shift = load_shift(&mut tx, org, shift_id).await?;
        let (_, workers) = cancel_shift_row(&mut tx, actor, &shift, t).await?;
        to_notify.extend(workers);
    }
    notify_workers(
        &mut tx,
        org,
        &unique(to_notify),
        "shift.cancelled",
        "Shift cancelled",
        "A shift you were assigned to has been cancelled.",
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(after)
}

// ---------- shifts ----------

/// Creates a shift in `draft`. Location and role must be active; the event, when set, must exist.
pub async fn create_shift(store: &Store, actor: &Actor, input: NewShift) -> Result<Shift> {
    actor.require(Permission::SchedulesWrite)?;
    validate_new_shift(&input)?;
    let org = actor.organization_id;
    let mut tx = store.begin().await?;
    check_location(&mut tx, org, input.location_id, "location_id").await?;
    check_role(&mut tx, org, input.role_id, "role_id").await?;
    if let Some(ev) = input.event_id {
        check_event(&mut tx, org, ev, "event_id").await?;
    }
    let t = now();
    let s = Shift {
        id: new_id(),
        organization_id: org,
        event_id: input.event_id,
        location_id: input.location_id,
        role_id: input.role_id,
        starts_at: input.starts_at,
        ends_at: input.ends_at,
        unpaid_break_minutes: input.unpaid_break_minutes.unwrap_or(0),
        headcount: input.headcount.unwrap_or(1),
        fill_method: input.fill_method.unwrap_or_default(),
        pay_override: input.pay_override,
        notes: input.notes,
        status: ShiftStatus::Draft,
        published_at: None,
        created_at: t,
        updated_at: t,
    };
    insert_shift(&mut tx, &s).await?;
    audit::record(&mut tx, actor, "create", SHIFT, s.id, None::<&()>, Some(&s)).await?;
    tx.commit().await.map_err(db_err)?;
    Ok(s)
}

/// One shift with its assigned workers and open slots.
pub async fn get_shift(store: &Store, actor: &Actor, id: Uuid) -> Result<ShiftView> {
    actor.require(Permission::SchedulesRead)?;
    let org = actor.organization_id;
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    let scope = scopes::worker_scope(&mut conn, actor).await?;
    let shift = load_shift(&mut conn, org, id).await?;
    let view = shift_view(&mut conn, org, shift).await?;
    if !shift_in_scope(&scope, actor, &view) {
        return Err(Error::Forbidden("shift is outside your scope".into()));
    }
    Ok(view)
}

/// Whether a scoped actor may see a shift: open shifts, and shifts with at least one assignee in
/// scope. Shifts staffed only by workers outside the scope are hidden. Unscoped actors see all.
fn shift_in_scope(scope: &Option<HashSet<Uuid>>, actor: &Actor, view: &ShiftView) -> bool {
    view.assigned.is_empty()
        || view
            .assigned
            .iter()
            .any(|a| scopes::allows(scope, actor, a.worker_id))
}

/// Shifts matching the filter, in start order. `from` and `to` are work dates in each location's time zone.
pub async fn list_shifts(store: &Store, actor: &Actor, f: &ShiftFilter) -> Result<Vec<ShiftView>> {
    actor.require(Permission::SchedulesRead)?;
    check_range(f.from, f.to)?;
    let org = actor.organization_id;
    let (lower, upper) = window(f.from, f.to);
    let status = f.status.map(ShiftStatus::as_str);
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    let scope = scopes::worker_scope(&mut conn, actor).await?;
    let rows = sqlx::query_as::<_, ShiftRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {SHIFT_COLS} FROM shifts WHERE organization_id = ?
         AND (? IS NULL OR location_id = ?)
         AND (? IS NULL OR event_id = ?)
         AND (? IS NULL OR role_id = ?)
         AND (? IS NULL OR status = ?)
         AND (? IS NULL OR id IN (SELECT shift_id FROM shift_assignments
                                  WHERE organization_id = ? AND worker_id = ? AND status = 'assigned'))
         AND (? IS NULL OR starts_at >= ?)
         AND (? IS NULL OR starts_at < ?)
         ORDER BY starts_at, id"
    )))
    .bind(org)
    .bind(f.location_id)
    .bind(f.location_id)
    .bind(f.event_id)
    .bind(f.event_id)
    .bind(f.role_id)
    .bind(f.role_id)
    .bind(status)
    .bind(status)
    .bind(f.worker_id)
    .bind(org)
    .bind(f.worker_id)
    .bind(lower)
    .bind(lower)
    .bind(upper)
    .bind(upper)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;
    let mut shifts = rows
        .into_iter()
        .map(Shift::try_from)
        .collect::<Result<Vec<_>>>()?;
    let zones = zones(&mut conn, org).await?;
    keep_work_dates(&mut shifts, &zones, f.from, f.to);
    let mut out = Vec::with_capacity(shifts.len());
    for s in shifts {
        let view = shift_view(&mut conn, org, s).await?;
        if shift_in_scope(&scope, actor, &view) {
            out.push(view);
        }
    }
    Ok(out)
}

/// Changes a shift. Cancelled shifts cannot change. Changing a published shift notifies its assigned workers.
/// Headcount cannot drop below the number of assigned workers.
pub async fn update_shift(
    store: &Store,
    actor: &Actor,
    id: Uuid,
    input: UpdateShift,
) -> Result<Shift> {
    actor.require(Permission::SchedulesWrite)?;
    let org = actor.organization_id;
    let before = fetch_shift(store, org, id).await?;
    if before.status == ShiftStatus::Cancelled {
        return Err(Error::Conflict("shift is cancelled".into()));
    }
    let mut after = before.clone();
    if let Some(ev) = input.event_id {
        after.event_id = ev;
    }
    if let Some(loc) = input.location_id {
        after.location_id = loc;
    }
    if let Some(role) = input.role_id {
        after.role_id = role;
    }
    if let Some(s) = input.starts_at {
        after.starts_at = s;
    }
    if let Some(e) = input.ends_at {
        after.ends_at = e;
    }
    if let Some(b) = input.unpaid_break_minutes {
        after.unpaid_break_minutes = b;
    }
    if let Some(h) = input.headcount {
        after.headcount = h;
    }
    if let Some(f) = input.fill_method {
        after.fill_method = f;
    }
    if let Some(p) = input.pay_override {
        after.pay_override = p;
    }
    if let Some(n) = input.notes {
        after.notes = n;
    }
    validate_shift_values(
        after.starts_at,
        after.ends_at,
        after.unpaid_break_minutes,
        after.headcount,
        after.pay_override.as_ref(),
        after.notes.as_deref(),
    )?;
    after.updated_at = now();
    let mut tx = store.begin().await?;
    if after.location_id != before.location_id {
        check_location(&mut tx, org, after.location_id, "location_id").await?;
    }
    if after.role_id != before.role_id {
        check_role(&mut tx, org, after.role_id, "role_id").await?;
    }
    if let Some(ev) = after.event_id
        && after.event_id != before.event_id
    {
        check_event(&mut tx, org, ev, "event_id").await?;
    }
    let assigned = assigned_worker_ids(&mut tx, org, id).await?;
    if i64::try_from(assigned.len()).unwrap_or(i64::MAX) > i64::from(after.headcount) {
        return Err(field_error(
            "headcount",
            "is below the number of assigned workers",
        ));
    }
    write_shift(&mut tx, &after).await?;
    audit::record(
        &mut tx,
        actor,
        "update",
        SHIFT,
        id,
        Some(&before),
        Some(&after),
    )
    .await?;
    if before.status == ShiftStatus::Published {
        notify_workers(
            &mut tx,
            org,
            &assigned,
            "shift.changed",
            "Shift changed",
            "A shift you are assigned to has changed.",
        )
        .await?;
    }
    tx.commit().await.map_err(db_err)?;
    Ok(after)
}

/// Publishes draft shifts in one transaction. Already-published shifts are returned unchanged.
/// Any cancelled shift fails the whole call. Each published shift emits `shift.published` and notifies its workers.
pub async fn publish_shifts(store: &Store, actor: &Actor, ids: &[Uuid]) -> Result<Vec<Shift>> {
    actor.require(Permission::SchedulesWrite)?;
    validate_publish_ids(ids)?;
    let org = actor.organization_id;
    let mut unique_ids: Vec<Uuid> = Vec::new();
    for id in ids {
        if !unique_ids.contains(id) {
            unique_ids.push(*id);
        }
    }
    let t = now();
    let mut tx = store.begin().await?;
    let mut out = Vec::with_capacity(unique_ids.len());
    for id in unique_ids {
        let shift = load_shift(&mut tx, org, id).await?;
        match shift.status {
            ShiftStatus::Cancelled => return Err(Error::Conflict("shift is cancelled".into())),
            ShiftStatus::Published => out.push(shift),
            ShiftStatus::Draft => {
                let mut after = shift.clone();
                after.status = ShiftStatus::Published;
                after.published_at = Some(t);
                after.updated_at = t;
                write_shift(&mut tx, &after).await?;
                audit::record(
                    &mut tx,
                    actor,
                    "publish",
                    SHIFT,
                    id,
                    Some(&shift),
                    Some(&after),
                )
                .await?;
                emit(
                    &mut tx,
                    org,
                    "shift.published",
                    json!({
                        "shift_id": id,
                        "event_id": after.event_id,
                        "location_id": after.location_id,
                        "role_id": after.role_id,
                        "starts_at": after.starts_at,
                        "ends_at": after.ends_at,
                    }),
                )
                .await?;
                let workers = assigned_worker_ids(&mut tx, org, id).await?;
                notify_workers(
                    &mut tx,
                    org,
                    &workers,
                    "shift.published",
                    "Shift published",
                    "You have been assigned to a published shift.",
                )
                .await?;
                out.push(after);
            }
        }
    }
    tx.commit().await.map_err(db_err)?;
    Ok(out)
}

/// Cancels one shift. Assigned workers of a published shift are notified. Assignments are kept as they are.
pub async fn cancel_shift(store: &Store, actor: &Actor, id: Uuid) -> Result<Shift> {
    actor.require(Permission::SchedulesWrite)?;
    let org = actor.organization_id;
    let before = fetch_shift(store, org, id).await?;
    if before.status == ShiftStatus::Cancelled {
        return Err(Error::Conflict("shift is already cancelled".into()));
    }
    let mut tx = store.begin().await?;
    let (after, workers) = cancel_shift_row(&mut tx, actor, &before, now()).await?;
    notify_workers(
        &mut tx,
        org,
        &workers,
        "shift.cancelled",
        "Shift cancelled",
        "A shift you were assigned to has been cancelled.",
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(after)
}

// ---------- assignments ----------

/// Result of an assignment: the assignment row plus the `Warn` findings the manager should see.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct AssignResult {
    #[serde(flatten)]
    pub assignment: Assignment,
    pub warnings: Vec<ConflictWarning>,
}

/// Assigns a worker to a shift. Fails with `Conflict` when the shift is full, and with `Validation` when
/// a conflict or minor-worker rule blocks it. Notifies the worker when the shift is published. Emits
/// `shift.assigned`. Warnings are dropped here; use `assign_with_warnings` to see them.
pub async fn assign(
    store: &Store,
    actor: &Actor,
    shift_id: Uuid,
    worker_id: Uuid,
) -> Result<Assignment> {
    Ok(assign_with_warnings(store, actor, shift_id, worker_id)
        .await?
        .assignment)
}

/// Like `assign`, and also returns the non-blocking conflict warnings (overtime, rest, school day).
pub async fn assign_with_warnings(
    store: &Store,
    actor: &Actor,
    shift_id: Uuid,
    worker_id: Uuid,
) -> Result<AssignResult> {
    actor.require(Permission::SchedulesWrite)?;
    let mut tx = store.begin().await?;
    scopes::require_in_scope(&mut tx, actor, worker_id).await?;
    let r = assign_in_tx_with_warnings(
        &mut tx,
        &store.crypto,
        actor,
        shift_id,
        worker_id,
        AssignmentStatus::Assigned,
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(r)
}

/// Writes an assignment with the given status inside the caller's transaction (used by WP-303).
/// See `assign_in_tx_with_warnings` for the checks. The warnings are dropped.
/// The caller has already made the permission or self-service check for `actor`.
pub async fn assign_in_tx(
    tx: &mut Tx,
    crypto: &Crypto,
    actor: &Actor,
    shift_id: Uuid,
    worker_id: Uuid,
    status: AssignmentStatus,
) -> Result<Assignment> {
    Ok(
        assign_in_tx_with_warnings(tx, crypto, actor, shift_id, worker_id, status)
            .await?
            .assignment,
    )
}

/// Writes an assignment with the given status inside the caller's transaction (used by WP-303).
/// Checks the shift is not cancelled, the worker can be scheduled, the worker is not already assigned,
/// and (for `assigned` or `offered`) that a slot is open. For those two statuses it also runs the conflict
/// and minor-worker checks; a blocking finding fails with `Validation`. Writes the audit entry and the
/// `shift.assigned` event. Notifies the worker only for `assigned` on a published shift.
/// The caller has already made the permission or self-service check for `actor`.
pub async fn assign_in_tx_with_warnings(
    tx: &mut Tx,
    crypto: &Crypto,
    actor: &Actor,
    shift_id: Uuid,
    worker_id: Uuid,
    status: AssignmentStatus,
) -> Result<AssignResult> {
    let org = actor.organization_id;
    let shift = load_shift(tx, org, shift_id).await?;
    if shift.status == ShiftStatus::Cancelled {
        return Err(Error::Conflict("shift is cancelled".into()));
    }
    check_worker(tx, org, worker_id).await?;
    let existing = find_assignment(tx, org, shift_id, worker_id).await?;
    if existing
        .as_ref()
        .is_some_and(|e| e.status == AssignmentStatus::Assigned)
    {
        return Err(Error::Conflict(
            "worker is already assigned to this shift".into(),
        ));
    }
    let mut warnings = Vec::new();
    if matches!(
        status,
        AssignmentStatus::Assigned | AssignmentStatus::Offered
    ) {
        let taken = assigned_for(tx, org, shift_id).await?.len();
        if open_slots(shift.headcount, taken) == 0 {
            return Err(Error::Conflict("shift is full".into()));
        }
        warnings = conflicts::check_assignment(tx, crypto, org, shift_id, worker_id).await?;
    }
    let t = now();
    let before = existing.clone();
    let a = match existing {
        Some(prev) => {
            let a = Assignment {
                status,
                assigned_by: actor.user_id,
                updated_at: t,
                ..prev
            };
            write_assignment(tx, &a).await?;
            a
        }
        None => {
            let a = Assignment {
                id: new_id(),
                organization_id: org,
                shift_id,
                worker_id,
                status,
                assigned_by: actor.user_id,
                created_at: t,
                updated_at: t,
            };
            insert_assignment(tx, &a).await?;
            a
        }
    };
    audit::record(
        tx,
        actor,
        "assign",
        ASSIGNMENT,
        a.id,
        before.as_ref(),
        Some(&a),
    )
    .await?;
    if status == AssignmentStatus::Assigned && shift.status == ShiftStatus::Published {
        notify_workers(
            tx,
            org,
            &[worker_id],
            "shift.assigned",
            "Shift assigned",
            "You have been assigned to a shift.",
        )
        .await?;
    }
    emit(
        tx,
        org,
        "shift.assigned",
        json!({
            "shift_id": shift_id,
            "worker_id": worker_id,
            "assignment_id": a.id,
            "status": status.as_str(),
        }),
    )
    .await?;
    Ok(AssignResult {
        assignment: a,
        warnings,
    })
}

/// Removes a worker from a shift (status `removed`). Applies to `assigned` and `offered` rows.
pub async fn unassign(
    store: &Store,
    actor: &Actor,
    shift_id: Uuid,
    worker_id: Uuid,
) -> Result<Assignment> {
    actor.require(Permission::SchedulesWrite)?;
    let org = actor.organization_id;
    let mut tx = store.begin().await?;
    scopes::require_in_scope(&mut tx, actor, worker_id).await?;
    let prev = find_assignment(&mut tx, org, shift_id, worker_id)
        .await?
        .filter(|a| {
            matches!(
                a.status,
                AssignmentStatus::Assigned | AssignmentStatus::Offered
            )
        })
        .ok_or(Error::NotFound(ASSIGNMENT))?;
    let a = Assignment {
        status: AssignmentStatus::Removed,
        updated_at: now(),
        ..prev.clone()
    };
    write_assignment(&mut tx, &a).await?;
    audit::record(
        &mut tx,
        actor,
        "unassign",
        ASSIGNMENT,
        a.id,
        Some(&prev),
        Some(&a),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(a)
}

/// Display names for shifts shown to workers, loaded once per request: job role names, location names with
/// time zones, and event names. Workers cannot read those tables through the API, so the names travel with
/// the shift.
pub(crate) struct ShiftNames {
    roles: HashMap<Uuid, String>,
    locations: HashMap<Uuid, (String, String)>,
    events: HashMap<Uuid, String>,
}

/// Loads the name lookups for one organization.
pub(crate) async fn shift_names(conn: &mut SqliteConnection, org: Uuid) -> Result<ShiftNames> {
    let roles: Vec<(Uuid, String)> =
        sqlx::query_as("SELECT id, name FROM job_roles WHERE organization_id = ?")
            .bind(org)
            .fetch_all(&mut *conn)
            .await
            .map_err(db_err)?;
    let locations: Vec<(Uuid, String, String)> =
        sqlx::query_as("SELECT id, name, time_zone FROM work_locations WHERE organization_id = ?")
            .bind(org)
            .fetch_all(&mut *conn)
            .await
            .map_err(db_err)?;
    let events: Vec<(Uuid, String)> =
        sqlx::query_as("SELECT id, name FROM events WHERE organization_id = ?")
            .bind(org)
            .fetch_all(&mut *conn)
            .await
            .map_err(db_err)?;
    Ok(ShiftNames {
        roles: roles.into_iter().collect(),
        locations: locations
            .into_iter()
            .map(|(id, name, tz)| (id, (name, tz)))
            .collect(),
        events: events.into_iter().collect(),
    })
}

impl ShiftNames {
    /// Adds the names to a shift. Unknown references get empty names (or UTC), never an error.
    pub(crate) fn decorate(&self, shift: Shift) -> MyShift {
        let (location_name, location_time_zone) = self
            .locations
            .get(&shift.location_id)
            .cloned()
            .unwrap_or_else(|| (String::new(), "UTC".to_string()));
        MyShift {
            role_name: self.roles.get(&shift.role_id).cloned().unwrap_or_default(),
            location_name,
            location_time_zone,
            event_name: shift.event_id.and_then(|e| self.events.get(&e).cloned()),
            shift,
        }
    }
}

/// The signed-in worker's published shifts where they are assigned. A user with no linked worker sees none.
/// No permission is needed: this is self-service. Each shift carries its role, location and event names.
pub async fn my_shifts(
    store: &Store,
    actor: &Actor,
    from: Option<NaiveDate>,
    to: Option<NaiveDate>,
) -> Result<Vec<MyShift>> {
    let Some(worker_id) = actor.worker_id else {
        return Ok(Vec::new());
    };
    check_range(from, to)?;
    let org = actor.organization_id;
    let (lower, upper) = window(from, to);
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    let rows = sqlx::query_as::<_, ShiftRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {SHIFT_COLS} FROM shifts WHERE organization_id = ? AND status = 'published'
         AND id IN (SELECT shift_id FROM shift_assignments
                    WHERE organization_id = ? AND worker_id = ? AND status = 'assigned')
         AND (? IS NULL OR starts_at >= ?) AND (? IS NULL OR starts_at < ?)
         ORDER BY starts_at, id"
    )))
    .bind(org)
    .bind(org)
    .bind(worker_id)
    .bind(lower)
    .bind(lower)
    .bind(upper)
    .bind(upper)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;
    let mut shifts = rows
        .into_iter()
        .map(Shift::try_from)
        .collect::<Result<Vec<_>>>()?;
    let zones = zones(&mut conn, org).await?;
    keep_work_dates(&mut shifts, &zones, from, to);
    let names = shift_names(&mut conn, org).await?;
    Ok(shifts.into_iter().map(|s| names.decorate(s)).collect())
}

/// The job roles the signed-in worker may clock in under: the roles on their current compensation agreement's
/// lines. A line with no role covers every role, in which case every active job role is returned. A worker
/// with no agreement in force gets none. Self-service; a user with no linked worker is refused.
pub async fn my_roles(store: &Store, actor: &Actor) -> Result<Vec<JobRoleRef>> {
    let Some(worker_id) = actor.worker_id else {
        return Err(Error::Forbidden(
            "no worker record is linked to this account".into(),
        ));
    };
    let org = actor.organization_id;
    let on = now().date_naive();
    // Runs on the pool, so it is called before this function takes its own connection.
    let lines = current_agreement(store, actor, worker_id, on)
        .await?
        .map(|a| a.lines)
        .unwrap_or_default();
    let all_roles = lines.iter().any(|l| l.role_id.is_none());
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    let roles: Vec<(Uuid, String, bool)> = sqlx::query_as(
        "SELECT id, name, active FROM job_roles WHERE organization_id = ? ORDER BY name, id",
    )
    .bind(org)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;
    Ok(roles
        .into_iter()
        .filter(|(id, _, active)| {
            if all_roles {
                *active
            } else {
                lines.iter().any(|l| l.role_id == Some(*id))
            }
        })
        .map(|(id, name, _)| JobRoleRef { id, name })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{actor_with, setup};
    use crate::users::{NewUser, create_user};
    use crate::{organization, roles, workers};
    use chrono::TimeZone;
    use hrms_core::auth::AccessRole;
    use hrms_core::money::Cents;
    use hrms_core::organization::{Address, NewLegalEmployer, NewWorkLocation};
    use hrms_core::roles::{Eeo1Category, NewJobRole, PayBasis as RolePayBasis, WorkerEligibility};
    use hrms_core::workers::{FlsaStatus, NewWorker, WorkerType};
    use serde_json::{Map, json};

    struct Fixture {
        store: Store,
        owner: Actor,
        location: Uuid,
        role: Uuid,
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

    async fn fixture() -> Fixture {
        let (store, owner) = setup().await;
        let employer = organization::create_legal_employer(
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
        let location = organization::create_work_location(
            &store,
            &owner,
            NewWorkLocation {
                legal_employer_id: employer.id,
                name: "HQ".into(),
                address: addr(),
                time_zone: "America/New_York".into(),
            },
        )
        .await
        .unwrap();
        let role = roles::create_job_role(
            &store,
            &owner,
            NewJobRole {
                name: "Server".into(),
                description: None,
                default_pay_basis: RolePayBasis::PerShift,
                default_rate: Some(Cents(10000)),
                eligibility: WorkerEligibility::Both,
                workers_comp_code: None,
                eeo1_category: Some(Eeo1Category::ServiceWorkers),
                flsa_exempt_eligible: None,
            },
        )
        .await
        .unwrap();
        Fixture {
            store,
            owner,
            location: location.id,
            role: role.id,
        }
    }

    impl Fixture {
        /// An employee in the given status, with a linked user account.
        async fn worker(&self, first: &str, status: &str) -> (Uuid, Actor) {
            let employer = organization::list_legal_employers(&self.store, &self.owner)
                .await
                .unwrap()
                .remove(0);
            let w = workers::create_worker(
                &self.store,
                &self.owner,
                NewWorker {
                    legal_first_name: first.into(),
                    legal_middle_name: None,
                    legal_last_name: "Lee".into(),
                    preferred_name: None,
                    email: None,
                    phone: None,
                    address: None,
                    custom_fields: Default::default(),
                    worker_type: WorkerType::Employee,
                    status: WorkerStatus::Candidate,
                    legal_employer_id: employer.id,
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
            sqlx::query("UPDATE workers SET status = ? WHERE id = ?")
                .bind(status)
                .bind(w.id)
                .execute(&self.store.pool)
                .await
                .unwrap();
            let u = create_user(
                &self.store,
                &self.owner,
                NewUser {
                    email: format!("{}@test.dev", new_id()),
                    display_name: first.into(),
                    password: None,
                    roles: vec![AccessRole::Employee],
                    worker_id: Some(w.id),
                },
            )
            .await
            .unwrap();
            let token = crate::users::create_token(
                &self.store,
                &self.owner,
                u.id,
                "test",
                hrms_core::auth::ActorType::User,
            )
            .await
            .unwrap();
            let actor = crate::users::authenticate(&self.store, &token)
                .await
                .unwrap();
            (w.id, actor)
        }

        async fn event(&self, actor: &Actor) -> Event {
            create_event(
                &self.store,
                actor,
                NewEvent {
                    name: "Wedding weekend".into(),
                    location_id: Some(self.location),
                    starts_on: NaiveDate::from_ymd_opt(2026, 12, 12).unwrap(),
                    ends_on: NaiveDate::from_ymd_opt(2026, 12, 13).unwrap(),
                    notes: None,
                    custom_fields: Map::new(),
                },
            )
            .await
            .unwrap()
        }

        fn shift_input(&self, event: Option<Uuid>, start_hour: u32, headcount: i32) -> NewShift {
            NewShift {
                event_id: event,
                location_id: self.location,
                role_id: self.role,
                starts_at: Utc
                    .with_ymd_and_hms(2026, 12, 12, start_hour, 0, 0)
                    .unwrap(),
                ends_at: Utc
                    .with_ymd_and_hms(2026, 12, 12, start_hour + 6, 0, 0)
                    .unwrap(),
                unpaid_break_minutes: Some(30),
                headcount: Some(headcount),
                fill_method: None,
                pay_override: None,
                notes: None,
            }
        }
    }

    async fn notifications(store: &Store, user_id: Uuid, kind: &str) -> i64 {
        sqlx::query_as::<_, (i64,)>(
            "SELECT COUNT(*) FROM notifications WHERE user_id = ? AND kind = ?",
        )
        .bind(user_id)
        .bind(kind)
        .fetch_one(&store.pool)
        .await
        .unwrap()
        .0
    }

    async fn webhooks(store: &Store, event: &str) -> i64 {
        sqlx::query_as::<_, (i64,)>("SELECT COUNT(*) FROM webhook_events WHERE event = ?")
            .bind(event)
            .fetch_one(&store.pool)
            .await
            .unwrap()
            .0
    }

    fn validation_fields<T: std::fmt::Debug>(r: Result<T>) -> Vec<String> {
        match r {
            Err(Error::Validation(errs)) => errs.into_iter().map(|e| e.field).collect(),
            other => panic!("expected validation error, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn create_assign_publish_notifies_and_emits() {
        let f = fixture().await;
        let (worker, worker_actor) = f.worker("Ana", "active").await;
        let event = f.event(&f.owner).await;
        assert_eq!(event.status, EventStatus::Draft);
        let shift = create_shift(&f.store, &f.owner, f.shift_input(Some(event.id), 9, 2))
            .await
            .unwrap();
        assert_eq!(shift.status, ShiftStatus::Draft);
        assert_eq!(shift.fill_method, FillMethod::Assign);

        let a = assign(&f.store, &f.owner, shift.id, worker).await.unwrap();
        assert_eq!(a.status, AssignmentStatus::Assigned);
        // A draft shift does not notify its workers. The shift.assigned event is emitted either way.
        let user_id = worker_actor.user_id;
        assert_eq!(notifications(&f.store, user_id, "shift.assigned").await, 0);

        let published = publish_shifts(&f.store, &f.owner, &[shift.id])
            .await
            .unwrap();
        assert_eq!(published[0].status, ShiftStatus::Published);
        assert!(published[0].published_at.is_some());
        assert_eq!(notifications(&f.store, user_id, "shift.published").await, 1);
        assert_eq!(webhooks(&f.store, "shift.published").await, 1);
        assert_eq!(webhooks(&f.store, "shift.assigned").await, 1);
    }

    #[tokio::test]
    async fn assigning_published_shift_notifies_and_emits_assigned() {
        let f = fixture().await;
        let (worker, worker_actor) = f.worker("Ana", "active").await;
        let shift = create_shift(&f.store, &f.owner, f.shift_input(None, 9, 2))
            .await
            .unwrap();
        publish_shifts(&f.store, &f.owner, &[shift.id])
            .await
            .unwrap();
        assign(&f.store, &f.owner, shift.id, worker).await.unwrap();
        assert_eq!(
            notifications(&f.store, worker_actor.user_id, "shift.assigned").await,
            1
        );
        assert_eq!(webhooks(&f.store, "shift.assigned").await, 1);
    }

    #[tokio::test]
    async fn full_shift_is_conflict() {
        let f = fixture().await;
        let (w1, _) = f.worker("Ana", "active").await;
        let (w2, _) = f.worker("Ben", "onboarding").await;
        let shift = create_shift(&f.store, &f.owner, f.shift_input(None, 9, 1))
            .await
            .unwrap();
        assign(&f.store, &f.owner, shift.id, w1).await.unwrap();
        assert!(matches!(
            assign(&f.store, &f.owner, shift.id, w2).await,
            Err(Error::Conflict(_))
        ));
        assert!(matches!(
            assign(&f.store, &f.owner, shift.id, w1).await,
            Err(Error::Conflict(_))
        ));
    }

    #[tokio::test]
    async fn terminated_and_candidate_workers_cannot_be_assigned() {
        let f = fixture().await;
        let (gone, _) = f.worker("Gone", "terminated").await;
        let (new_hire, _) = f.worker("New", "candidate").await;
        let shift = create_shift(&f.store, &f.owner, f.shift_input(None, 9, 3))
            .await
            .unwrap();
        assert_eq!(
            validation_fields(assign(&f.store, &f.owner, shift.id, gone).await),
            ["worker_id"]
        );
        assert_eq!(
            validation_fields(assign(&f.store, &f.owner, shift.id, new_hire).await),
            ["worker_id"]
        );
        assert_eq!(
            validation_fields(assign(&f.store, &f.owner, shift.id, new_id()).await),
            ["worker_id"]
        );
    }

    #[tokio::test]
    async fn unassign_frees_slot_and_reassign_reuses_row() {
        let f = fixture().await;
        let (w, _) = f.worker("Ana", "active").await;
        let shift = create_shift(&f.store, &f.owner, f.shift_input(None, 9, 1))
            .await
            .unwrap();
        let first = assign(&f.store, &f.owner, shift.id, w).await.unwrap();
        let removed = unassign(&f.store, &f.owner, shift.id, w).await.unwrap();
        assert_eq!(removed.status, AssignmentStatus::Removed);
        assert_eq!(removed.id, first.id);
        assert!(matches!(
            unassign(&f.store, &f.owner, shift.id, w).await,
            Err(Error::NotFound(_))
        ));
        let again = assign(&f.store, &f.owner, shift.id, w).await.unwrap();
        assert_eq!(again.id, first.id);
        assert_eq!(again.status, AssignmentStatus::Assigned);
        let view = get_shift(&f.store, &f.owner, shift.id).await.unwrap();
        assert_eq!(view.open_slots, 0);
        assert_eq!(view.assigned.len(), 1);
    }

    #[tokio::test]
    async fn cancel_event_cancels_shifts_and_notifies_assigned() {
        let f = fixture().await;
        let (w, w_actor) = f.worker("Ana", "active").await;
        let event = f.event(&f.owner).await;
        let s1 = create_shift(&f.store, &f.owner, f.shift_input(Some(event.id), 9, 2))
            .await
            .unwrap();
        let s2 = create_shift(&f.store, &f.owner, f.shift_input(Some(event.id), 15, 2))
            .await
            .unwrap();
        assign(&f.store, &f.owner, s1.id, w).await.unwrap();
        publish_shifts(&f.store, &f.owner, &[s1.id]).await.unwrap();

        let cancelled = cancel_event(&f.store, &f.owner, event.id).await.unwrap();
        assert_eq!(cancelled.status, EventStatus::Cancelled);
        let v1 = get_shift(&f.store, &f.owner, s1.id).await.unwrap();
        let v2 = get_shift(&f.store, &f.owner, s2.id).await.unwrap();
        assert_eq!(v1.shift.status, ShiftStatus::Cancelled);
        assert_eq!(v2.shift.status, ShiftStatus::Cancelled);
        assert_eq!(
            notifications(&f.store, w_actor.user_id, "shift.cancelled").await,
            1
        );
        assert!(matches!(
            cancel_event(&f.store, &f.owner, event.id).await,
            Err(Error::Conflict(_))
        ));
        assert!(matches!(
            update_event(
                &f.store,
                &f.owner,
                event.id,
                UpdateEvent {
                    name: Some("x".into()),
                    ..Default::default()
                }
            )
            .await,
            Err(Error::Conflict(_))
        ));
    }

    #[tokio::test]
    async fn publishing_cancelled_shift_is_conflict() {
        let f = fixture().await;
        let shift = create_shift(&f.store, &f.owner, f.shift_input(None, 9, 1))
            .await
            .unwrap();
        cancel_shift(&f.store, &f.owner, shift.id).await.unwrap();
        assert!(matches!(
            publish_shifts(&f.store, &f.owner, &[shift.id]).await,
            Err(Error::Conflict(_))
        ));
        assert!(matches!(
            update_shift(
                &f.store,
                &f.owner,
                shift.id,
                UpdateShift {
                    headcount: Some(2),
                    ..Default::default()
                }
            )
            .await,
            Err(Error::Conflict(_))
        ));
    }

    #[tokio::test]
    async fn publish_is_all_or_nothing_and_idempotent() {
        let f = fixture().await;
        let a = create_shift(&f.store, &f.owner, f.shift_input(None, 9, 1))
            .await
            .unwrap();
        let b = create_shift(&f.store, &f.owner, f.shift_input(None, 15, 1))
            .await
            .unwrap();
        publish_shifts(&f.store, &f.owner, &[a.id]).await.unwrap();
        // Publishing again is a no-op; the draft is published alongside it.
        let out = publish_shifts(&f.store, &f.owner, &[a.id, b.id, a.id])
            .await
            .unwrap();
        assert_eq!(out.len(), 2);
        assert!(out.iter().all(|s| s.status == ShiftStatus::Published));
        // Only the draft (b) emits; the already-published shift (a) does not emit again.
        assert_eq!(webhooks(&f.store, "shift.published").await, 2);
        assert!(matches!(
            publish_shifts(&f.store, &f.owner, &[]).await,
            Err(Error::Validation(_))
        ));
    }

    #[tokio::test]
    async fn update_published_shift_notifies_and_guards_headcount() {
        let f = fixture().await;
        let (w1, w1_actor) = f.worker("Ana", "active").await;
        let (w2, _) = f.worker("Ben", "active").await;
        let shift = create_shift(&f.store, &f.owner, f.shift_input(None, 9, 2))
            .await
            .unwrap();
        assign(&f.store, &f.owner, shift.id, w1).await.unwrap();
        assign(&f.store, &f.owner, shift.id, w2).await.unwrap();
        publish_shifts(&f.store, &f.owner, &[shift.id])
            .await
            .unwrap();
        assert_eq!(
            validation_fields(
                update_shift(
                    &f.store,
                    &f.owner,
                    shift.id,
                    UpdateShift {
                        headcount: Some(1),
                        ..Default::default()
                    }
                )
                .await
            ),
            ["headcount"]
        );
        let updated = update_shift(
            &f.store,
            &f.owner,
            shift.id,
            UpdateShift {
                notes: Some(Some("Bring black shoes".into())),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(updated.notes.as_deref(), Some("Bring black shoes"));
        assert_eq!(
            notifications(&f.store, w1_actor.user_id, "shift.changed").await,
            1
        );
    }

    #[tokio::test]
    async fn worker_sees_only_their_published_shifts() {
        let f = fixture().await;
        let (w, w_actor) = f.worker("Ana", "active").await;
        let (_, other_actor) = f.worker("Ben", "active").await;
        let shift = create_shift(&f.store, &f.owner, f.shift_input(None, 9, 2))
            .await
            .unwrap();
        assign(&f.store, &f.owner, shift.id, w).await.unwrap();
        // Draft: invisible to the worker.
        assert!(
            my_shifts(&f.store, &w_actor, None, None)
                .await
                .unwrap()
                .is_empty()
        );
        publish_shifts(&f.store, &f.owner, &[shift.id])
            .await
            .unwrap();
        let mine = my_shifts(&f.store, &w_actor, None, None).await.unwrap();
        assert_eq!(mine.len(), 1);
        assert_eq!(mine[0].shift.id, shift.id);
        // Another worker sees nothing; an account with no worker link sees nothing.
        assert!(
            my_shifts(&f.store, &other_actor, None, None)
                .await
                .unwrap()
                .is_empty()
        );
        assert!(
            my_shifts(&f.store, &f.owner, None, None)
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn my_shifts_carry_names_and_my_roles_follow_the_agreement() {
        use crate::agreements::create_agreement;
        use hrms_core::agreements::{NewAgreement, PayBasis, PayLineInput};

        let f = fixture().await;
        let (w, w_actor) = f.worker("Ana", "active").await;
        let event = f.event(&f.owner).await;
        let shift = create_shift(&f.store, &f.owner, f.shift_input(Some(event.id), 9, 2))
            .await
            .unwrap();
        assign(&f.store, &f.owner, shift.id, w).await.unwrap();
        publish_shifts(&f.store, &f.owner, &[shift.id])
            .await
            .unwrap();

        // Names: role, location with its time zone, and the event name.
        let mine = my_shifts(&f.store, &w_actor, None, None).await.unwrap();
        assert_eq!(mine.len(), 1);
        assert_eq!(mine[0].shift.id, shift.id);
        assert_eq!(mine[0].role_name, "Server");
        assert_eq!(mine[0].location_name, "HQ");
        assert_eq!(mine[0].location_time_zone, "America/New_York");
        assert_eq!(mine[0].event_name.as_deref(), Some("Wedding weekend"));

        // A shift without an event has no event name.
        let bare = create_shift(&f.store, &f.owner, f.shift_input(None, 16, 1))
            .await
            .unwrap();
        assign(&f.store, &f.owner, bare.id, w).await.unwrap();
        publish_shifts(&f.store, &f.owner, &[bare.id])
            .await
            .unwrap();
        let mine = my_shifts(&f.store, &w_actor, None, None).await.unwrap();
        let bare_row = mine.iter().find(|s| s.shift.id == bare.id).unwrap();
        assert_eq!(bare_row.event_name, None);

        // Roles: no agreement means none; a worker without a linked worker is refused.
        assert!(my_roles(&f.store, &w_actor).await.unwrap().is_empty());
        assert!(matches!(
            my_roles(&f.store, &f.owner).await,
            Err(Error::Forbidden(_))
        ));

        let bartender = roles::create_job_role(
            &f.store,
            &f.owner,
            NewJobRole {
                name: "Bartender".into(),
                description: None,
                default_pay_basis: RolePayBasis::PerShift,
                default_rate: Some(Cents(10000)),
                eligibility: WorkerEligibility::Both,
                workers_comp_code: None,
                eeo1_category: Some(Eeo1Category::ServiceWorkers),
                flsa_exempt_eligible: None,
            },
        )
        .await
        .unwrap();
        let line = |role: Option<Uuid>| PayLineInput {
            role_id: role,
            basis: PayBasis::Hourly,
            amount: Cents(2000),
            unit_label: None,
            commission_bps: None,
            commission_base: None,
            draw: None,
            overtime_eligible: false,
            description: None,
        };
        create_agreement(
            &f.store,
            &f.owner,
            w,
            NewAgreement {
                effective_date: NaiveDate::from_ymd_opt(2025, 1, 1).unwrap(),
                lines: vec![line(Some(f.role))],
                notes: None,
            },
        )
        .await
        .unwrap();
        let names = my_roles(&f.store, &w_actor).await.unwrap();
        assert_eq!(names.len(), 1);
        assert_eq!(names[0].id, f.role);
        assert_eq!(names[0].name, "Server");

        // A line with no role covers every active role.
        create_agreement(
            &f.store,
            &f.owner,
            w,
            NewAgreement {
                effective_date: NaiveDate::from_ymd_opt(2026, 1, 1).unwrap(),
                lines: vec![line(None)],
                notes: None,
            },
        )
        .await
        .unwrap();
        let all = my_roles(&f.store, &w_actor).await.unwrap();
        let ids: Vec<Uuid> = all.iter().map(|r| r.id).collect();
        assert_eq!(all.len(), 2);
        assert!(ids.contains(&f.role) && ids.contains(&bartender.id));
    }

    #[tokio::test]
    async fn list_filters_by_work_date_in_location_zone() {
        let f = fixture().await;
        // 02:00 UTC on Dec 13 is still Dec 12 in New York.
        let late = NewShift {
            starts_at: Utc.with_ymd_and_hms(2026, 12, 13, 2, 0, 0).unwrap(),
            ends_at: Utc.with_ymd_and_hms(2026, 12, 13, 6, 0, 0).unwrap(),
            ..f.shift_input(None, 9, 1)
        };
        create_shift(&f.store, &f.owner, late).await.unwrap();
        create_shift(&f.store, &f.owner, f.shift_input(None, 9, 1))
            .await
            .unwrap();
        let on_12 = ShiftFilter {
            from: NaiveDate::from_ymd_opt(2026, 12, 12),
            to: NaiveDate::from_ymd_opt(2026, 12, 12),
            ..Default::default()
        };
        assert_eq!(
            list_shifts(&f.store, &f.owner, &on_12).await.unwrap().len(),
            2
        );
        let on_13 = ShiftFilter {
            from: NaiveDate::from_ymd_opt(2026, 12, 13),
            to: NaiveDate::from_ymd_opt(2026, 12, 13),
            ..Default::default()
        };
        assert!(
            list_shifts(&f.store, &f.owner, &on_13)
                .await
                .unwrap()
                .is_empty()
        );
        let by_status = ShiftFilter {
            status: Some(ShiftStatus::Published),
            ..Default::default()
        };
        assert!(
            list_shifts(&f.store, &f.owner, &by_status)
                .await
                .unwrap()
                .is_empty()
        );
        let bad_range = ShiftFilter {
            from: NaiveDate::from_ymd_opt(2026, 12, 13),
            to: NaiveDate::from_ymd_opt(2026, 12, 12),
            ..Default::default()
        };
        assert_eq!(
            validation_fields(list_shifts(&f.store, &f.owner, &bad_range).await),
            ["to"]
        );
    }

    #[tokio::test]
    async fn shift_validation_and_references_checked() {
        let f = fixture().await;
        let mut bad = f.shift_input(None, 9, 1);
        bad.ends_at = bad.starts_at;
        assert_eq!(
            validation_fields(create_shift(&f.store, &f.owner, bad).await),
            ["ends_at"]
        );
        let missing_role = NewShift {
            role_id: new_id(),
            ..f.shift_input(None, 9, 1)
        };
        assert_eq!(
            validation_fields(create_shift(&f.store, &f.owner, missing_role).await),
            ["role_id"]
        );
        let missing_event = f.shift_input(Some(new_id()), 9, 1);
        assert_eq!(
            validation_fields(create_shift(&f.store, &f.owner, missing_event).await),
            ["event_id"]
        );
    }

    #[tokio::test]
    async fn event_validation_and_inactive_location() {
        let f = fixture().await;
        let bad = NewEvent {
            name: " ".into(),
            location_id: None,
            starts_on: NaiveDate::from_ymd_opt(2026, 12, 12).unwrap(),
            ends_on: NaiveDate::from_ymd_opt(2026, 12, 1).unwrap(),
            notes: None,
            custom_fields: Map::new(),
        };
        assert_eq!(
            validation_fields(create_event(&f.store, &f.owner, bad).await),
            ["name", "ends_on"]
        );
        let loc = organization::update_work_location(
            &f.store,
            &f.owner,
            f.location,
            hrms_core::organization::UpdateWorkLocation {
                active: Some(false),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert!(!loc.active);
        let new_ev = NewEvent {
            name: "Gala".into(),
            location_id: Some(f.location),
            starts_on: NaiveDate::from_ymd_opt(2026, 12, 12).unwrap(),
            ends_on: NaiveDate::from_ymd_opt(2026, 12, 12).unwrap(),
            notes: None,
            custom_fields: Map::new(),
        };
        assert_eq!(
            validation_fields(create_event(&f.store, &f.owner, new_ev).await),
            ["location_id"]
        );
    }

    #[tokio::test]
    async fn permissions_enforced() {
        let f = fixture().await;
        let accountant = actor_with(&f.store, &f.owner, &[AccessRole::Accountant]).await;
        let manager = actor_with(&f.store, &f.owner, &[AccessRole::Manager]).await;
        assert!(matches!(
            create_event(
                &f.store,
                &accountant,
                NewEvent {
                    name: "Gala".into(),
                    location_id: None,
                    starts_on: NaiveDate::from_ymd_opt(2026, 12, 12).unwrap(),
                    ends_on: NaiveDate::from_ymd_opt(2026, 12, 12).unwrap(),
                    notes: None,
                    custom_fields: Map::new(),
                }
            )
            .await,
            Err(Error::Forbidden(_))
        ));
        assert!(matches!(
            create_shift(&f.store, &accountant, f.shift_input(None, 9, 1)).await,
            Err(Error::Forbidden(_))
        ));
        // Accountants can read the schedule; managers can write it.
        assert!(
            list_shifts(&f.store, &accountant, &ShiftFilter::default())
                .await
                .unwrap()
                .is_empty()
        );
        let s = create_shift(&f.store, &manager, f.shift_input(None, 9, 1))
            .await
            .unwrap();
        assert!(matches!(
            publish_shifts(&f.store, &accountant, &[s.id]).await,
            Err(Error::Forbidden(_))
        ));
    }

    #[tokio::test]
    async fn other_organizations_are_invisible() {
        let f = fixture().await;
        let event = f.event(&f.owner).await;
        let shift = create_shift(&f.store, &f.owner, f.shift_input(Some(event.id), 9, 1))
            .await
            .unwrap();
        let other = Actor {
            organization_id: new_id(),
            ..f.owner.clone()
        };
        assert!(matches!(
            get_event(&f.store, &other, event.id).await,
            Err(Error::NotFound(_))
        ));
        assert!(matches!(
            get_shift(&f.store, &other, shift.id).await,
            Err(Error::NotFound(_))
        ));
        assert!(
            list_events(&f.store, &other, None, None)
                .await
                .unwrap()
                .is_empty()
        );
        assert!(
            list_shifts(&f.store, &other, &ShiftFilter::default())
                .await
                .unwrap()
                .is_empty()
        );
        assert!(matches!(
            assign(&f.store, &other, shift.id, new_id()).await,
            Err(Error::NotFound(SHIFT))
        ));
    }

    #[tokio::test]
    async fn event_list_overlaps_range_and_update_merges_dates() {
        let f = fixture().await;
        let event = f.event(&f.owner).await;
        let overlapping = list_events(
            &f.store,
            &f.owner,
            NaiveDate::from_ymd_opt(2026, 12, 13),
            NaiveDate::from_ymd_opt(2026, 12, 20),
        )
        .await
        .unwrap();
        assert_eq!(overlapping.len(), 1);
        assert!(
            list_events(
                &f.store,
                &f.owner,
                NaiveDate::from_ymd_opt(2027, 1, 1),
                None
            )
            .await
            .unwrap()
            .is_empty()
        );
        // Moving only the end before the start fails on the merged range.
        assert_eq!(
            validation_fields(
                update_event(
                    &f.store,
                    &f.owner,
                    event.id,
                    UpdateEvent {
                        ends_on: NaiveDate::from_ymd_opt(2026, 12, 1),
                        ..Default::default()
                    },
                )
                .await
            ),
            ["ends_on"]
        );
        assert!(matches!(
            update_event(
                &f.store,
                &f.owner,
                event.id,
                UpdateEvent {
                    status: Some(EventStatus::Cancelled),
                    ..Default::default()
                },
            )
            .await,
            Err(Error::Validation(_))
        ));
    }

    #[tokio::test]
    async fn custom_fields_follow_event_definitions() {
        let f = fixture().await;
        let mut fields = Map::new();
        fields.insert("unknown_key".into(), json!("x"));
        let input = NewEvent {
            name: "Gala".into(),
            location_id: None,
            starts_on: NaiveDate::from_ymd_opt(2026, 12, 12).unwrap(),
            ends_on: NaiveDate::from_ymd_opt(2026, 12, 12).unwrap(),
            notes: None,
            custom_fields: fields,
        };
        assert!(matches!(
            create_event(&f.store, &f.owner, input).await,
            Err(Error::Validation(_))
        ));
    }
}
