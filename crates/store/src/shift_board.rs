//! Shift board (WP-303): claims, requests, drops, swaps and contractor gig offers.
//!
//! Every write runs in one transaction (`Store::begin` is `BEGIN IMMEDIATE`), writes the audit entry and
//! emits its webhook event in that transaction. Qualification reads run on the pool before the transaction
//! opens: the in-memory test store has a single connection, so no pool read may happen inside a transaction.
//! Slot checks and the assignment write go through `scheduling::assign_in_tx`, which does no permission check,
//! so each public function here makes its own check first.
use chrono::{DateTime, Duration, NaiveDate, Utc};
use hrms_core::auth::{Actor, Permission};
use hrms_core::ids::new_id;
use hrms_core::notifications::NewNotification;
use hrms_core::scheduling::{
    Assignment, AssignmentStatus, FillMethod, MyShift, Shift, ShiftStatus, open_slots,
};
use hrms_core::shift_board::*;
use hrms_core::time::local_date;
use hrms_core::workers::{WorkerStatus, WorkerType};
use hrms_core::{Error, FieldError, Result};
use serde_json::json;
use sqlx::SqliteConnection;
use uuid::Uuid;

use crate::Store;
use crate::agreements::current_agreement;
use crate::audit;
use crate::db::{Tx, db_err, now};
use crate::notifications::{notify, notify_permission_holders};
use crate::scheduling::{ShiftNames, assign_in_tx, load_shift, shift_names};
use crate::webhooks::emit;

const SHIFT_REQUEST: &str = "shift_request";
const SHIFT_DROP: &str = "shift_drop";
const SHIFT_SWAP: &str = "shift_swap";
const ASSIGNMENT: &str = "shift_assignment";
const SHIFT_OFFER: &str = "shift_offer";

/// Link used in worker notifications (the worker's shift board).
const BOARD_LINK: &str = "/me/board";

// ---------- rows ----------

#[derive(sqlx::FromRow)]
struct RequestRow {
    id: Uuid,
    organization_id: Uuid,
    shift_id: Uuid,
    worker_id: Uuid,
    status: String,
    decided_by: Option<Uuid>,
    decided_at: Option<DateTime<Utc>>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl TryFrom<RequestRow> for ShiftRequest {
    type Error = Error;

    fn try_from(r: RequestRow) -> Result<Self> {
        Ok(ShiftRequest {
            id: r.id,
            organization_id: r.organization_id,
            shift_id: r.shift_id,
            worker_id: r.worker_id,
            status: RequestStatus::parse(&r.status)
                .ok_or_else(|| bad("shift_requests", "status", &r.status))?,
            decided_by: r.decided_by,
            decided_at: r.decided_at,
            created_at: r.created_at,
            updated_at: r.updated_at,
        })
    }
}

#[derive(sqlx::FromRow)]
struct DropRow {
    id: Uuid,
    organization_id: Uuid,
    shift_id: Uuid,
    worker_id: Uuid,
    status: String,
    taken_by_worker_id: Option<Uuid>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl TryFrom<DropRow> for ShiftDrop {
    type Error = Error;

    fn try_from(r: DropRow) -> Result<Self> {
        Ok(ShiftDrop {
            id: r.id,
            organization_id: r.organization_id,
            shift_id: r.shift_id,
            worker_id: r.worker_id,
            status: DropStatus::parse(&r.status)
                .ok_or_else(|| bad("shift_drops", "status", &r.status))?,
            taken_by_worker_id: r.taken_by_worker_id,
            created_at: r.created_at,
            updated_at: r.updated_at,
        })
    }
}

#[derive(sqlx::FromRow)]
struct SwapRow {
    id: Uuid,
    organization_id: Uuid,
    requester_shift_id: Uuid,
    requester_worker_id: Uuid,
    target_shift_id: Uuid,
    target_worker_id: Uuid,
    status: String,
    decided_by: Option<Uuid>,
    completed_at: Option<DateTime<Utc>>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl TryFrom<SwapRow> for ShiftSwap {
    type Error = Error;

    fn try_from(r: SwapRow) -> Result<Self> {
        Ok(ShiftSwap {
            id: r.id,
            organization_id: r.organization_id,
            requester_shift_id: r.requester_shift_id,
            requester_worker_id: r.requester_worker_id,
            target_shift_id: r.target_shift_id,
            target_worker_id: r.target_worker_id,
            status: SwapStatus::parse(&r.status)
                .ok_or_else(|| bad("shift_swaps", "status", &r.status))?,
            decided_by: r.decided_by,
            completed_at: r.completed_at,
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
            status: AssignmentStatus::parse(&r.status)
                .ok_or_else(|| bad("shift_assignments", "status", &r.status))?,
            assigned_by: r.assigned_by,
            created_at: r.created_at,
            updated_at: r.updated_at,
        })
    }
}

const REQUEST_COLS: &str = "id, organization_id, shift_id, worker_id, status, decided_by, decided_at, created_at, updated_at";
const DROP_COLS: &str =
    "id, organization_id, shift_id, worker_id, status, taken_by_worker_id, created_at, updated_at";
const SWAP_COLS: &str = "id, organization_id, requester_shift_id, requester_worker_id, target_shift_id, target_worker_id, status, decided_by, completed_at, created_at, updated_at";
const ASSIGN_COLS: &str =
    "id, organization_id, shift_id, worker_id, status, assigned_by, created_at, updated_at";

fn bad(table: &str, col: &str, value: &str) -> Error {
    Error::internal(format!("{table}.{col} has bad value {value:?}"))
}

// ---------- helpers ----------

fn field_error(field: &str, message: &str) -> Error {
    Error::Validation(vec![FieldError::new(field, message)])
}

/// The rule every qualification failure reports (HTTP 422).
fn not_qualified() -> Error {
    field_error("shift_id", "you are not qualified for this shift")
}

/// The worker linked to the signed-in account. Self-service actions need one.
fn own_worker(actor: &Actor) -> Result<Uuid> {
    actor
        .worker_id
        .ok_or_else(|| Error::Forbidden("account is not linked to a worker".into()))
}

fn require_self(actor: &Actor, worker_id: Uuid) -> Result<()> {
    if actor.is_self(worker_id) {
        Ok(())
    } else {
        Err(Error::Forbidden(
            "this action belongs to another worker".into(),
        ))
    }
}

/// A shift can take board actions only while published and not yet started.
fn ensure_open(shift: &Shift, t: DateTime<Utc>) -> Result<()> {
    if shift.status != ShiftStatus::Published {
        return Err(Error::Conflict("shift is not published".into()));
    }
    if shift.starts_at <= t {
        return Err(Error::Conflict("shift has already started".into()));
    }
    Ok(())
}

/// The board action on a shift needs the shift's fill method to match.
fn ensure_fill(shift: &Shift, fill: FillMethod) -> Result<()> {
    if shift.fill_method == fill {
        Ok(())
    } else {
        Err(Error::Conflict(format!(
            "shift does not take {}",
            match fill {
                FillMethod::Claim => "claims",
                FillMethod::Request => "requests",
                FillMethod::Assign => "self-service fills",
            }
        )))
    }
}

async fn fetch_shift(store: &Store, org: Uuid, id: Uuid) -> Result<Shift> {
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    load_shift(&mut conn, org, id).await
}

async fn load_request(conn: &mut SqliteConnection, org: Uuid, id: Uuid) -> Result<ShiftRequest> {
    sqlx::query_as::<_, RequestRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {REQUEST_COLS} FROM shift_requests WHERE organization_id = ? AND id = ?"
    )))
    .bind(org)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)?
    .ok_or(Error::NotFound(SHIFT_REQUEST))?
    .try_into()
}

async fn load_drop(conn: &mut SqliteConnection, org: Uuid, id: Uuid) -> Result<ShiftDrop> {
    sqlx::query_as::<_, DropRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {DROP_COLS} FROM shift_drops WHERE organization_id = ? AND id = ?"
    )))
    .bind(org)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)?
    .ok_or(Error::NotFound(SHIFT_DROP))?
    .try_into()
}

async fn load_swap(conn: &mut SqliteConnection, org: Uuid, id: Uuid) -> Result<ShiftSwap> {
    sqlx::query_as::<_, SwapRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {SWAP_COLS} FROM shift_swaps WHERE organization_id = ? AND id = ?"
    )))
    .bind(org)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)?
    .ok_or(Error::NotFound(SHIFT_SWAP))?
    .try_into()
}

async fn fetch_request(store: &Store, org: Uuid, id: Uuid) -> Result<ShiftRequest> {
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    load_request(&mut conn, org, id).await
}

async fn fetch_drop(store: &Store, org: Uuid, id: Uuid) -> Result<ShiftDrop> {
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    load_drop(&mut conn, org, id).await
}

async fn fetch_swap(store: &Store, org: Uuid, id: Uuid) -> Result<ShiftSwap> {
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    load_swap(&mut conn, org, id).await
}

struct WorkerInfo {
    status: WorkerStatus,
    worker_type: WorkerType,
}

async fn worker_info(
    conn: &mut SqliteConnection,
    org: Uuid,
    worker_id: Uuid,
) -> Result<Option<WorkerInfo>> {
    let row: Option<(String, String)> = sqlx::query_as(
        "SELECT status, worker_type FROM workers WHERE organization_id = ? AND id = ?",
    )
    .bind(org)
    .bind(worker_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)?;
    row.map(|(status, worker_type)| -> Result<WorkerInfo> {
        Ok(WorkerInfo {
            status: WorkerStatus::parse(&status)
                .ok_or_else(|| bad("workers", "status", &status))?,
            worker_type: WorkerType::parse(&worker_type)
                .ok_or_else(|| bad("workers", "worker_type", &worker_type))?,
        })
    })
    .transpose()
}

/// The shift's work date in its location's time zone.
async fn shift_date(conn: &mut SqliteConnection, org: Uuid, shift: &Shift) -> Result<NaiveDate> {
    let tz: Option<(String,)> =
        sqlx::query_as("SELECT time_zone FROM work_locations WHERE organization_id = ? AND id = ?")
            .bind(org)
            .bind(shift.location_id)
            .fetch_optional(&mut *conn)
            .await
            .map_err(db_err)?;
    let tz = tz.map_or_else(|| "UTC".to_string(), |r| r.0);
    Ok(local_date(shift.starts_at, &tz))
}

/// Whether a worker may work a shift: not terminated, and the agreement in force on the shift's work date
/// has a line for its role or a default line. Runs on the pool, so call it before `store.begin()`.
async fn is_qualified(
    store: &Store,
    actor: &Actor,
    worker_id: Uuid,
    shift: &Shift,
) -> Result<bool> {
    let org = actor.organization_id;
    let date = {
        let mut conn = store.pool.acquire().await.map_err(db_err)?;
        let Some(info) = worker_info(&mut conn, org, worker_id).await? else {
            return Ok(false);
        };
        if matches!(info.status, WorkerStatus::Terminated) {
            return Ok(false);
        }
        shift_date(&mut conn, org, shift).await?
    };
    // The agreement read needs AgreementsRead, which managers do not hold. The caller has already made its own
    // permission check, and only a yes or no leaves this function, so the read runs as the worker.
    let reader = Actor {
        worker_id: Some(worker_id),
        ..actor.clone()
    };
    let agreement = current_agreement(store, &reader, worker_id, date).await?;
    Ok(agreement.is_some_and(|a| covers_role(&a.lines, shift.role_id)))
}

async fn assignment_row(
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

/// Workers holding status `assigned` on a shift, optionally leaving one out.
async fn assigned_count(
    conn: &mut SqliteConnection,
    org: Uuid,
    shift_id: Uuid,
    exclude: Option<Uuid>,
) -> Result<usize> {
    let n: (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM shift_assignments
         WHERE organization_id = ? AND shift_id = ? AND status = 'assigned' AND (? IS NULL OR worker_id != ?)",
    )
    .bind(org)
    .bind(shift_id)
    .bind(exclude)
    .bind(exclude)
    .fetch_one(&mut *conn)
    .await
    .map_err(db_err)?;
    Ok(usize::try_from(n.0).unwrap_or(0))
}

/// Moves one worker's assignment on a shift to `to`, audits it and returns the stored row.
async fn set_assignment_status(
    tx: &mut Tx,
    actor: &Actor,
    shift_id: Uuid,
    worker_id: Uuid,
    to: AssignmentStatus,
    action: &str,
) -> Result<Assignment> {
    let org = actor.organization_id;
    let before = assignment_row(tx, org, shift_id, worker_id)
        .await?
        .ok_or(Error::NotFound(ASSIGNMENT))?;
    let t = now();
    sqlx::query(
        "UPDATE shift_assignments SET status = ?, updated_at = ? WHERE organization_id = ? AND id = ?",
    )
    .bind(to.as_str())
    .bind(t)
    .bind(org)
    .bind(before.id)
    .execute(&mut **tx)
    .await
    .map_err(db_err)?;
    let after = Assignment {
        status: to,
        updated_at: t,
        ..before.clone()
    };
    audit::record(
        tx,
        actor,
        action,
        ASSIGNMENT,
        before.id,
        Some(&json!({ "status": before.status.as_str() })),
        Some(&json!({ "status": after.status.as_str() })),
    )
    .await?;
    Ok(after)
}

/// In-app notification to every active user linked to the worker.
async fn notify_worker(
    tx: &mut Tx,
    org: Uuid,
    worker_id: Uuid,
    kind: &str,
    title: &str,
    body: &str,
) -> Result<()> {
    let users: Vec<(Uuid,)> = sqlx::query_as(
        "SELECT id FROM users WHERE organization_id = ? AND worker_id = ? AND active = 1",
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
                link: Some(BOARD_LINK.into()),
            },
        )
        .await?;
    }
    Ok(())
}

/// In-app notification to every user who can manage schedules.
async fn notify_managers(
    tx: &mut Tx,
    org: Uuid,
    kind: &str,
    title: &str,
    body: &str,
) -> Result<()> {
    notify_permission_holders(tx, org, Permission::SchedulesWrite, kind, title, body, None).await
}

async fn insert_request(tx: &mut Tx, r: &ShiftRequest) -> Result<()> {
    sqlx::query(
        "INSERT INTO shift_requests (id, organization_id, shift_id, worker_id, status, decided_by, decided_at, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(r.id)
    .bind(r.organization_id)
    .bind(r.shift_id)
    .bind(r.worker_id)
    .bind(r.status.as_str())
    .bind(r.decided_by)
    .bind(r.decided_at)
    .bind(r.created_at)
    .bind(r.updated_at)
    .execute(&mut **tx)
    .await
    .map_err(db_err)?;
    Ok(())
}

async fn write_request(tx: &mut Tx, r: &ShiftRequest) -> Result<()> {
    sqlx::query(
        "UPDATE shift_requests SET status = ?, decided_by = ?, decided_at = ?, updated_at = ?
         WHERE organization_id = ? AND id = ?",
    )
    .bind(r.status.as_str())
    .bind(r.decided_by)
    .bind(r.decided_at)
    .bind(r.updated_at)
    .bind(r.organization_id)
    .bind(r.id)
    .execute(&mut **tx)
    .await
    .map_err(db_err)?;
    Ok(())
}

async fn insert_drop(tx: &mut Tx, d: &ShiftDrop) -> Result<()> {
    sqlx::query(
        "INSERT INTO shift_drops (id, organization_id, shift_id, worker_id, status, taken_by_worker_id, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(d.id)
    .bind(d.organization_id)
    .bind(d.shift_id)
    .bind(d.worker_id)
    .bind(d.status.as_str())
    .bind(d.taken_by_worker_id)
    .bind(d.created_at)
    .bind(d.updated_at)
    .execute(&mut **tx)
    .await
    .map_err(db_err)?;
    Ok(())
}

async fn write_drop(tx: &mut Tx, d: &ShiftDrop) -> Result<()> {
    sqlx::query(
        "UPDATE shift_drops SET status = ?, taken_by_worker_id = ?, updated_at = ?
         WHERE organization_id = ? AND id = ?",
    )
    .bind(d.status.as_str())
    .bind(d.taken_by_worker_id)
    .bind(d.updated_at)
    .bind(d.organization_id)
    .bind(d.id)
    .execute(&mut **tx)
    .await
    .map_err(db_err)?;
    Ok(())
}

async fn insert_swap(tx: &mut Tx, s: &ShiftSwap) -> Result<()> {
    sqlx::query(
        "INSERT INTO shift_swaps (id, organization_id, requester_shift_id, requester_worker_id, target_shift_id,
         target_worker_id, status, decided_by, completed_at, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(s.id)
    .bind(s.organization_id)
    .bind(s.requester_shift_id)
    .bind(s.requester_worker_id)
    .bind(s.target_shift_id)
    .bind(s.target_worker_id)
    .bind(s.status.as_str())
    .bind(s.decided_by)
    .bind(s.completed_at)
    .bind(s.created_at)
    .bind(s.updated_at)
    .execute(&mut **tx)
    .await
    .map_err(db_err)?;
    Ok(())
}

async fn write_swap(tx: &mut Tx, s: &ShiftSwap) -> Result<()> {
    sqlx::query(
        "UPDATE shift_swaps SET status = ?, decided_by = ?, completed_at = ?, updated_at = ?
         WHERE organization_id = ? AND id = ?",
    )
    .bind(s.status.as_str())
    .bind(s.decided_by)
    .bind(s.completed_at)
    .bind(s.updated_at)
    .bind(s.organization_id)
    .bind(s.id)
    .execute(&mut **tx)
    .await
    .map_err(db_err)?;
    Ok(())
}

// ---------- board ----------

/// The signed-in worker's board: published, future shifts they can take, plus dropped shifts they can take.
/// A shift appears only when the worker is qualified for its role and it has an open slot. A user with no
/// linked worker sees an empty board. Self-service; no permission needed.
pub async fn my_board(store: &Store, actor: &Actor) -> Result<Vec<BoardItem>> {
    let Some(worker_id) = actor.worker_id else {
        return Ok(Vec::new());
    };
    let org = actor.organization_id;
    let t = now();
    let (open_ids, drops, names): (Vec<(Uuid,)>, Vec<(Uuid, Uuid)>, ShiftNames) = {
        let mut conn = store.pool.acquire().await.map_err(db_err)?;
        let open_ids: Vec<(Uuid,)> = sqlx::query_as(
            "SELECT id FROM shifts WHERE organization_id = ? AND status = 'published' AND starts_at > ?
             AND fill_method IN ('claim', 'request')
             AND id NOT IN (SELECT shift_id FROM shift_assignments
                            WHERE organization_id = ? AND worker_id = ? AND status IN ('assigned', 'offered'))
             ORDER BY starts_at, id",
        )
        .bind(org)
        .bind(t)
        .bind(org)
        .bind(worker_id)
        .fetch_all(&mut *conn)
        .await
        .map_err(db_err)?;
        let drops: Vec<(Uuid, Uuid)> = sqlx::query_as(
            "SELECT d.id, d.shift_id FROM shift_drops d JOIN shifts s ON s.id = d.shift_id
             WHERE d.organization_id = ? AND d.status = 'open' AND d.worker_id != ?
             AND s.status = 'published' AND s.starts_at > ?
             AND d.shift_id NOT IN (SELECT shift_id FROM shift_assignments
                                    WHERE organization_id = ? AND worker_id = ? AND status IN ('assigned', 'offered'))
             ORDER BY s.starts_at, d.id",
        )
        .bind(org)
        .bind(worker_id)
        .bind(t)
        .bind(org)
        .bind(worker_id)
        .fetch_all(&mut *conn)
        .await
        .map_err(db_err)?;
        let names = shift_names(&mut conn, org).await?;
        (open_ids, drops, names)
    };

    let mut items = Vec::new();
    for (shift_id,) in open_ids {
        let shift = fetch_shift(store, org, shift_id).await?;
        let Some(action) = board_action(shift.fill_method) else {
            continue;
        };
        let taken = {
            let mut conn = store.pool.acquire().await.map_err(db_err)?;
            assigned_count(&mut conn, org, shift.id, None).await?
        };
        let open = open_slots(shift.headcount, taken);
        if open == 0 || !is_qualified(store, actor, worker_id, &shift).await? {
            continue;
        }
        items.push(board_item(names.decorate(shift), action, open, None));
    }
    for (drop_id, shift_id) in drops {
        let drop = fetch_drop(store, org, drop_id).await?;
        let shift = fetch_shift(store, org, shift_id).await?;
        // The dropper is still assigned until someone takes the shift, so their slot counts as open.
        let taken = {
            let mut conn = store.pool.acquire().await.map_err(db_err)?;
            assigned_count(&mut conn, org, shift.id, Some(drop.worker_id)).await?
        };
        let open = open_slots(shift.headcount, taken);
        if open == 0 || !is_qualified(store, actor, worker_id, &shift).await? {
            continue;
        }
        items.push(board_item(
            names.decorate(shift),
            BoardAction::Take,
            open,
            Some(drop.id),
        ));
    }
    items.sort_by_key(|a| (a.shift.starts_at, a.shift.id));
    Ok(items)
}

/// Builds a board entry from a shift with its names.
fn board_item(
    shift: MyShift,
    action: BoardAction,
    open_slots: i32,
    drop_id: Option<Uuid>,
) -> BoardItem {
    BoardItem {
        shift: shift.shift,
        role_name: shift.role_name,
        location_name: shift.location_name,
        location_time_zone: shift.location_time_zone,
        event_name: shift.event_name,
        action,
        open_slots,
        drop_id,
    }
}

// ---------- self-service lists ----------

/// The signed-in worker's `offered` assignments on published, future shifts (contractor gig offers), oldest
/// shift first. Accept or decline with the offer routes. A user with no linked worker sees none.
pub async fn my_offers(store: &Store, actor: &Actor) -> Result<Vec<MyOffer>> {
    let Some(worker_id) = actor.worker_id else {
        return Ok(Vec::new());
    };
    let org = actor.organization_id;
    let t = now();
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    let rows: Vec<(Uuid, Uuid)> = sqlx::query_as(
        "SELECT a.id, a.shift_id FROM shift_assignments a JOIN shifts s ON s.id = a.shift_id
         WHERE a.organization_id = ? AND a.worker_id = ? AND a.status = 'offered'
         AND s.status = 'published' AND s.starts_at > ?
         ORDER BY s.starts_at, s.id",
    )
    .bind(org)
    .bind(worker_id)
    .bind(t)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;
    let names = shift_names(&mut conn, org).await?;
    let mut out = Vec::with_capacity(rows.len());
    for (assignment_id, shift_id) in rows {
        let shift = load_shift(&mut conn, org, shift_id).await?;
        out.push(MyOffer {
            shift: names.decorate(shift),
            assignment_id,
        });
    }
    Ok(out)
}

/// The signed-in worker's own `open` drops, so they can cancel them. A user with no linked worker sees none.
pub async fn my_drops(store: &Store, actor: &Actor) -> Result<Vec<ShiftDrop>> {
    let Some(worker_id) = actor.worker_id else {
        return Ok(Vec::new());
    };
    let org = actor.organization_id;
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    sqlx::query_as::<_, DropRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {DROP_COLS} FROM shift_drops
         WHERE organization_id = ? AND worker_id = ? AND status = 'open'
         ORDER BY created_at, id"
    )))
    .bind(org)
    .bind(worker_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?
    .into_iter()
    .map(ShiftDrop::try_from)
    .collect()
}

/// Drops in the organization, newest first, optionally filtered by status. Needs `SchedulesRead`.
pub async fn list_drops(
    store: &Store,
    actor: &Actor,
    f: &ShiftDropFilter,
) -> Result<Vec<ShiftDrop>> {
    actor.require(Permission::SchedulesRead)?;
    let status = f.status.map(DropStatus::as_str);
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    sqlx::query_as::<_, DropRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {DROP_COLS} FROM shift_drops
         WHERE organization_id = ? AND (? IS NULL OR status = ?)
         ORDER BY created_at DESC, id DESC"
    )))
    .bind(actor.organization_id)
    .bind(status)
    .bind(status)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?
    .into_iter()
    .map(ShiftDrop::try_from)
    .collect()
}

/// Shifts the signed-in worker could swap with: published shifts with the same role as `my_shift_id`, starting
/// within the next 30 days, held by exactly one other worker. `my_shift_id` must be a shift the caller is
/// assigned to, else 404. The only worker detail returned is the holder's id and first name.
pub async fn swap_candidates(
    store: &Store,
    actor: &Actor,
    my_shift_id: Uuid,
) -> Result<Vec<SwapCandidate>> {
    let Some(worker_id) = actor.worker_id else {
        return Err(Error::NotFound("shift"));
    };
    let org = actor.organization_id;
    let t = now();
    let horizon = t + Duration::days(30);
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    let mine = load_shift(&mut conn, org, my_shift_id).await?;
    let held: Option<(Uuid,)> = sqlx::query_as(
        "SELECT id FROM shift_assignments
         WHERE organization_id = ? AND shift_id = ? AND worker_id = ? AND status = 'assigned'",
    )
    .bind(org)
    .bind(my_shift_id)
    .bind(worker_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)?;
    if held.is_none() {
        return Err(Error::NotFound("shift"));
    }
    let ids: Vec<(Uuid,)> = sqlx::query_as(
        "SELECT s.id FROM shifts s
         WHERE s.organization_id = ? AND s.status = 'published' AND s.role_id = ?
         AND s.id != ? AND s.starts_at > ? AND s.starts_at <= ?
         AND (SELECT COUNT(*) FROM shift_assignments a
              WHERE a.organization_id = s.organization_id AND a.shift_id = s.id AND a.status = 'assigned') = 1
         AND EXISTS (SELECT 1 FROM shift_assignments a
                     WHERE a.organization_id = s.organization_id AND a.shift_id = s.id
                     AND a.status = 'assigned' AND a.worker_id != ?)
         ORDER BY s.starts_at, s.id",
    )
    .bind(org)
    .bind(mine.role_id)
    .bind(my_shift_id)
    .bind(t)
    .bind(horizon)
    .bind(worker_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;
    let names = shift_names(&mut conn, org).await?;
    let mut out = Vec::with_capacity(ids.len());
    for (shift_id,) in ids {
        let shift = load_shift(&mut conn, org, shift_id).await?;
        let (holder,): (Uuid,) = sqlx::query_as(
            "SELECT worker_id FROM shift_assignments
             WHERE organization_id = ? AND shift_id = ? AND status = 'assigned'",
        )
        .bind(org)
        .bind(shift_id)
        .fetch_one(&mut *conn)
        .await
        .map_err(db_err)?;
        let (legal_first, preferred): (String, Option<String>) = sqlx::query_as(
            "SELECT legal_first_name, preferred_name FROM workers WHERE organization_id = ? AND id = ?",
        )
        .bind(org)
        .bind(holder)
        .fetch_one(&mut *conn)
        .await
        .map_err(db_err)?;
        out.push(SwapCandidate {
            shift: names.decorate(shift),
            worker_id: holder,
            worker_first_name: preferred
                .filter(|p| !p.trim().is_empty())
                .unwrap_or(legal_first),
        });
    }
    Ok(out)
}

// ---------- claim ----------

/// Claims an open slot on a `claim` shift. First come, first served: the slot check and the assignment share
/// one transaction. Emits `shift.claimed` (and `shift.assigned` from the assignment).
pub async fn claim(store: &Store, actor: &Actor, shift_id: Uuid) -> Result<Assignment> {
    let worker_id = own_worker(actor)?;
    let org = actor.organization_id;
    let shift = fetch_shift(store, org, shift_id).await?;
    ensure_open(&shift, now())?;
    ensure_fill(&shift, FillMethod::Claim)?;
    if !is_qualified(store, actor, worker_id, &shift).await? {
        return Err(not_qualified());
    }
    let mut tx = store.begin().await?;
    let shift = load_shift(&mut tx, org, shift_id).await?;
    ensure_open(&shift, now())?;
    ensure_fill(&shift, FillMethod::Claim)?;
    let a = assign_in_tx(
        &mut tx,
        &store.crypto,
        actor,
        shift_id,
        worker_id,
        AssignmentStatus::Assigned,
    )
    .await?;
    emit(
        &mut tx,
        org,
        "shift.claimed",
        json!({ "shift_id": shift_id, "worker_id": worker_id, "assignment_id": a.id }),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(a)
}

// ---------- requests ----------

/// Asks for a slot on a `request` shift. The request stays pending until a manager decides.
pub async fn request_shift(store: &Store, actor: &Actor, shift_id: Uuid) -> Result<ShiftRequest> {
    let worker_id = own_worker(actor)?;
    let org = actor.organization_id;
    let shift = fetch_shift(store, org, shift_id).await?;
    ensure_open(&shift, now())?;
    ensure_fill(&shift, FillMethod::Request)?;
    if !is_qualified(store, actor, worker_id, &shift).await? {
        return Err(not_qualified());
    }
    let mut tx = store.begin().await?;
    let shift = load_shift(&mut tx, org, shift_id).await?;
    ensure_open(&shift, now())?;
    ensure_fill(&shift, FillMethod::Request)?;
    if assignment_row(&mut tx, org, shift_id, worker_id)
        .await?
        .is_some_and(|a| {
            matches!(
                a.status,
                AssignmentStatus::Assigned | AssignmentStatus::Offered
            )
        })
    {
        return Err(Error::Conflict("you are already on this shift".into()));
    }
    let pending: (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM shift_requests
         WHERE organization_id = ? AND shift_id = ? AND worker_id = ? AND status = 'pending'",
    )
    .bind(org)
    .bind(shift_id)
    .bind(worker_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(db_err)?;
    if pending.0 > 0 {
        return Err(Error::Conflict(
            "you have already requested this shift".into(),
        ));
    }
    let t = now();
    let r = ShiftRequest {
        id: new_id(),
        organization_id: org,
        shift_id,
        worker_id,
        status: RequestStatus::Pending,
        decided_by: None,
        decided_at: None,
        created_at: t,
        updated_at: t,
    };
    insert_request(&mut tx, &r).await?;
    audit::record(
        &mut tx,
        actor,
        "request",
        SHIFT_REQUEST,
        r.id,
        None::<&ShiftRequest>,
        Some(&r),
    )
    .await?;
    emit(
        &mut tx,
        org,
        "shift.requested",
        json!({ "request_id": r.id, "shift_id": shift_id, "worker_id": worker_id }),
    )
    .await?;
    notify_managers(
        &mut tx,
        org,
        "shift.requested",
        "Shift requested",
        "A worker asked for a slot on a shift.",
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(r)
}

/// Requests, newest first. Schedule readers see every request in the organization; other users see their own.
pub async fn list_requests(
    store: &Store,
    actor: &Actor,
    filter: &ShiftRequestFilter,
) -> Result<Vec<ShiftRequest>> {
    let scope = if actor.has(Permission::SchedulesRead) {
        None
    } else {
        Some(own_worker(actor)?)
    };
    let status = filter.status.map(RequestStatus::as_str);
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    sqlx::query_as::<_, RequestRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {REQUEST_COLS} FROM shift_requests
         WHERE organization_id = ? AND (? IS NULL OR status = ?) AND (? IS NULL OR worker_id = ?)
         ORDER BY created_at, id"
    )))
    .bind(actor.organization_id)
    .bind(status)
    .bind(status)
    .bind(scope)
    .bind(scope)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?
    .into_iter()
    .map(ShiftRequest::try_from)
    .collect()
}

/// Approves a pending request: assigns the worker (`Conflict` when the shift is full).
pub async fn approve_request(store: &Store, actor: &Actor, id: Uuid) -> Result<Assignment> {
    actor.require(Permission::SchedulesWrite)?;
    let org = actor.organization_id;
    let req = fetch_request(store, org, id).await?;
    if req.status != RequestStatus::Pending {
        return Err(Error::Conflict("request is not pending".into()));
    }
    let shift = fetch_shift(store, org, req.shift_id).await?;
    if !is_qualified(store, actor, req.worker_id, &shift).await? {
        return Err(not_qualified());
    }
    let mut tx = store.begin().await?;
    let mut req = load_request(&mut tx, org, id).await?;
    if req.status != RequestStatus::Pending {
        return Err(Error::Conflict("request is not pending".into()));
    }
    let shift = load_shift(&mut tx, org, req.shift_id).await?;
    ensure_open(&shift, now())?;
    let a = assign_in_tx(
        &mut tx,
        &store.crypto,
        actor,
        req.shift_id,
        req.worker_id,
        AssignmentStatus::Assigned,
    )
    .await?;
    let t = now();
    let before = req.clone();
    req.status = RequestStatus::Approved;
    req.decided_by = Some(actor.user_id);
    req.decided_at = Some(t);
    req.updated_at = t;
    write_request(&mut tx, &req).await?;
    audit::record(
        &mut tx,
        actor,
        "approve",
        SHIFT_REQUEST,
        id,
        Some(&before),
        Some(&req),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(a)
}

/// Declines a pending request and tells the worker.
pub async fn decline_request(store: &Store, actor: &Actor, id: Uuid) -> Result<ShiftRequest> {
    actor.require(Permission::SchedulesWrite)?;
    close_request(store, actor, id, RequestStatus::Declined).await
}

/// The worker withdraws their own pending request.
pub async fn withdraw_request(store: &Store, actor: &Actor, id: Uuid) -> Result<ShiftRequest> {
    close_request(store, actor, id, RequestStatus::Withdrawn).await
}

/// Moves a pending request to `to` (declined by a manager or withdrawn by its worker).
async fn close_request(
    store: &Store,
    actor: &Actor,
    id: Uuid,
    to: RequestStatus,
) -> Result<ShiftRequest> {
    let org = actor.organization_id;
    let mut tx = store.begin().await?;
    let mut req = load_request(&mut tx, org, id).await?;
    if to == RequestStatus::Withdrawn {
        require_self(actor, req.worker_id)?;
    }
    if req.status != RequestStatus::Pending {
        return Err(Error::Conflict("request is not pending".into()));
    }
    let t = now();
    let before = req.clone();
    req.status = to;
    req.updated_at = t;
    if to == RequestStatus::Declined {
        req.decided_by = Some(actor.user_id);
        req.decided_at = Some(t);
    }
    write_request(&mut tx, &req).await?;
    let (action, kind, title, body) = match to {
        RequestStatus::Declined => (
            "decline",
            "shift.request_declined",
            "Shift request declined",
            "Your request for a shift was declined.",
        ),
        _ => (
            "withdraw",
            "shift.request_withdrawn",
            "Shift request withdrawn",
            "A worker withdrew a request for a shift.",
        ),
    };
    audit::record(
        &mut tx,
        actor,
        action,
        SHIFT_REQUEST,
        id,
        Some(&before),
        Some(&req),
    )
    .await?;
    if to == RequestStatus::Declined {
        notify_worker(&mut tx, org, req.worker_id, kind, title, body).await?;
    } else {
        notify_managers(&mut tx, org, kind, title, body).await?;
    }
    tx.commit().await.map_err(db_err)?;
    Ok(req)
}

// ---------- drops ----------

/// Offers an assigned shift to anyone qualified. The worker stays assigned until someone takes it.
/// Shifts starting in less than two hours cannot be dropped.
pub async fn drop_shift(store: &Store, actor: &Actor, shift_id: Uuid) -> Result<ShiftDrop> {
    let worker_id = own_worker(actor)?;
    let org = actor.organization_id;
    let shift = fetch_shift(store, org, shift_id).await?;
    ensure_open(&shift, now())?;
    if !drop_allowed(shift.starts_at, now()) {
        return Err(Error::Conflict(
            "shifts starting in less than 2 hours cannot be dropped".into(),
        ));
    }
    let mut tx = store.begin().await?;
    let shift = load_shift(&mut tx, org, shift_id).await?;
    ensure_open(&shift, now())?;
    if !drop_allowed(shift.starts_at, now()) {
        return Err(Error::Conflict(
            "shifts starting in less than 2 hours cannot be dropped".into(),
        ));
    }
    let mine = assignment_row(&mut tx, org, shift_id, worker_id).await?;
    if !mine.is_some_and(|a| a.status == AssignmentStatus::Assigned) {
        return Err(Error::Conflict("you are not assigned to this shift".into()));
    }
    let open: (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM shift_drops WHERE organization_id = ? AND shift_id = ? AND worker_id = ? AND status = 'open'",
    )
    .bind(org)
    .bind(shift_id)
    .bind(worker_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(db_err)?;
    if open.0 > 0 {
        return Err(Error::Conflict(
            "you have already offered this shift".into(),
        ));
    }
    let t = now();
    let d = ShiftDrop {
        id: new_id(),
        organization_id: org,
        shift_id,
        worker_id,
        status: DropStatus::Open,
        taken_by_worker_id: None,
        created_at: t,
        updated_at: t,
    };
    insert_drop(&mut tx, &d).await?;
    audit::record(
        &mut tx,
        actor,
        "drop",
        SHIFT_DROP,
        d.id,
        None::<&ShiftDrop>,
        Some(&d),
    )
    .await?;
    emit(
        &mut tx,
        org,
        "shift.dropped",
        json!({ "drop_id": d.id, "shift_id": shift_id, "worker_id": worker_id }),
    )
    .await?;
    notify_managers(
        &mut tx,
        org,
        "shift.dropped",
        "Shift dropped",
        "A worker offered a shift for someone else to take.",
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(d)
}

/// Takes a dropped shift. In one transaction the dropper's assignment becomes `dropped` (freeing the slot)
/// and the taker is assigned. The taker must be qualified. Unqualified takers get a validation error.
pub async fn take_drop(store: &Store, actor: &Actor, drop_id: Uuid) -> Result<Assignment> {
    let taker = own_worker(actor)?;
    let org = actor.organization_id;
    let d = fetch_drop(store, org, drop_id).await?;
    if d.status != DropStatus::Open {
        return Err(Error::Conflict("drop is no longer open".into()));
    }
    if d.worker_id == taker {
        return Err(Error::Conflict(
            "you cannot take your own dropped shift".into(),
        ));
    }
    let shift = fetch_shift(store, org, d.shift_id).await?;
    ensure_open(&shift, now())?;
    if !is_qualified(store, actor, taker, &shift).await? {
        return Err(not_qualified());
    }
    let mut tx = store.begin().await?;
    let mut d = load_drop(&mut tx, org, drop_id).await?;
    if d.status != DropStatus::Open {
        return Err(Error::Conflict("drop is no longer open".into()));
    }
    let shift = load_shift(&mut tx, org, d.shift_id).await?;
    ensure_open(&shift, now())?;
    let dropper = assignment_row(&mut tx, org, shift.id, d.worker_id).await?;
    if !dropper.is_some_and(|a| a.status == AssignmentStatus::Assigned) {
        return Err(Error::Conflict(
            "the dropped shift is no longer assigned to its worker".into(),
        ));
    }
    set_assignment_status(
        &mut tx,
        actor,
        shift.id,
        d.worker_id,
        AssignmentStatus::Dropped,
        "drop_release",
    )
    .await?;
    let a = assign_in_tx(
        &mut tx,
        &store.crypto,
        actor,
        shift.id,
        taker,
        AssignmentStatus::Assigned,
    )
    .await?;
    let before = d.clone();
    let t = now();
    d.status = DropStatus::Taken;
    d.taken_by_worker_id = Some(taker);
    d.updated_at = t;
    write_drop(&mut tx, &d).await?;
    audit::record(
        &mut tx,
        actor,
        "take",
        SHIFT_DROP,
        drop_id,
        Some(&before),
        Some(&d),
    )
    .await?;
    emit(
        &mut tx,
        org,
        "shift.taken",
        json!({
            "drop_id": drop_id,
            "shift_id": shift.id,
            "worker_id": taker,
            "dropped_by_worker_id": d.worker_id,
        }),
    )
    .await?;
    notify_worker(
        &mut tx,
        org,
        d.worker_id,
        "shift.taken",
        "Shift taken",
        "Someone took the shift you dropped.",
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(a)
}

/// The dropper withdraws an open drop. They stay assigned.
pub async fn cancel_drop(store: &Store, actor: &Actor, drop_id: Uuid) -> Result<ShiftDrop> {
    let org = actor.organization_id;
    let mut tx = store.begin().await?;
    let mut d = load_drop(&mut tx, org, drop_id).await?;
    require_self(actor, d.worker_id)?;
    if d.status != DropStatus::Open {
        return Err(Error::Conflict("drop is no longer open".into()));
    }
    let before = d.clone();
    d.status = DropStatus::Cancelled;
    d.updated_at = now();
    write_drop(&mut tx, &d).await?;
    audit::record(
        &mut tx,
        actor,
        "cancel_drop",
        SHIFT_DROP,
        drop_id,
        Some(&before),
        Some(&d),
    )
    .await?;
    notify_managers(
        &mut tx,
        org,
        "shift.drop_cancelled",
        "Shift drop cancelled",
        "A worker took back a shift they had offered.",
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(d)
}

// ---------- swaps ----------

/// Checks one shift can be swapped: published and not yet started.
fn ensure_swappable(shift: &Shift, t: DateTime<Utc>) -> Result<()> {
    ensure_open(shift, t)
}

/// Proposes swapping the requester's assigned shift with another worker's assigned shift. The target worker is
/// the one assigned to `their_shift_id`, which must have exactly one worker. Neither shift may already be in
/// an open swap.
pub async fn propose_swap(
    store: &Store,
    actor: &Actor,
    input: ShiftSwapInput,
) -> Result<ShiftSwap> {
    validate_swap_input(&input)?;
    let requester = own_worker(actor)?;
    let org = actor.organization_id;
    let mut tx = store.begin().await?;
    let mine = load_shift(&mut tx, org, input.my_shift_id).await?;
    let theirs = load_shift(&mut tx, org, input.their_shift_id).await?;
    let t = now();
    ensure_swappable(&mine, t)?;
    ensure_swappable(&theirs, t)?;
    if !assignment_row(&mut tx, org, mine.id, requester)
        .await?
        .is_some_and(|a| a.status == AssignmentStatus::Assigned)
    {
        return Err(Error::Conflict("you are not assigned to your shift".into()));
    }
    let holders: Vec<(Uuid,)> = sqlx::query_as(
        "SELECT worker_id FROM shift_assignments
         WHERE organization_id = ? AND shift_id = ? AND status = 'assigned' ORDER BY created_at, id",
    )
    .bind(org)
    .bind(theirs.id)
    .fetch_all(&mut *tx)
    .await
    .map_err(db_err)?;
    let target = match holders.as_slice() {
        [] => {
            return Err(Error::Conflict(
                "their shift has no worker to swap with".into(),
            ));
        }
        [(w,)] => *w,
        _ => {
            return Err(field_error(
                "their_shift_id",
                "has more than one worker; a swap needs a single-worker shift",
            ));
        }
    };
    if target == requester {
        return Err(Error::Conflict(
            "you cannot swap a shift with yourself".into(),
        ));
    }
    let active: (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM shift_swaps
         WHERE organization_id = ? AND status IN ('proposed', 'accepted')
         AND (requester_shift_id IN (?, ?) OR target_shift_id IN (?, ?))",
    )
    .bind(org)
    .bind(mine.id)
    .bind(theirs.id)
    .bind(mine.id)
    .bind(theirs.id)
    .fetch_one(&mut *tx)
    .await
    .map_err(db_err)?;
    if active.0 > 0 {
        return Err(Error::Conflict(
            "one of these shifts is already in a swap".into(),
        ));
    }
    let s = ShiftSwap {
        id: new_id(),
        organization_id: org,
        requester_shift_id: mine.id,
        requester_worker_id: requester,
        target_shift_id: theirs.id,
        target_worker_id: target,
        status: SwapStatus::Proposed,
        decided_by: None,
        completed_at: None,
        created_at: t,
        updated_at: t,
    };
    insert_swap(&mut tx, &s).await?;
    audit::record(
        &mut tx,
        actor,
        "propose",
        SHIFT_SWAP,
        s.id,
        None::<&ShiftSwap>,
        Some(&s),
    )
    .await?;
    emit(
        &mut tx,
        org,
        "shift.swap_proposed",
        json!({ "swap_id": s.id, "requester_shift_id": mine.id, "target_shift_id": theirs.id }),
    )
    .await?;
    notify_worker(
        &mut tx,
        org,
        target,
        "shift.swap_proposed",
        "Swap proposed",
        "A worker proposed swapping shifts with you.",
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(s)
}

/// The target worker accepts a proposed swap. A manager still has to approve it.
pub async fn accept_swap(store: &Store, actor: &Actor, id: Uuid) -> Result<ShiftSwap> {
    let org = actor.organization_id;
    let mut tx = store.begin().await?;
    let mut s = load_swap(&mut tx, org, id).await?;
    require_self(actor, s.target_worker_id)?;
    if s.status != SwapStatus::Proposed {
        return Err(Error::Conflict("swap is not waiting for acceptance".into()));
    }
    let before = s.clone();
    s.status = SwapStatus::Accepted;
    s.updated_at = now();
    write_swap(&mut tx, &s).await?;
    audit::record(
        &mut tx,
        actor,
        "accept",
        SHIFT_SWAP,
        id,
        Some(&before),
        Some(&s),
    )
    .await?;
    notify_worker(
        &mut tx,
        org,
        s.requester_worker_id,
        "shift.swap_accepted",
        "Swap accepted",
        "The other worker accepted your shift swap. It now needs approval.",
    )
    .await?;
    notify_managers(
        &mut tx,
        org,
        "shift.swap_accepted",
        "Swap awaiting approval",
        "A shift swap was accepted and needs your approval.",
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(s)
}

/// A manager approves an accepted swap: both assignments are exchanged in one transaction and `shift.swapped`
/// is emitted. Both workers must still hold their shifts and be qualified for the other shift.
pub async fn approve_swap(store: &Store, actor: &Actor, id: Uuid) -> Result<ShiftSwap> {
    actor.require(Permission::SchedulesWrite)?;
    let org = actor.organization_id;
    let s = fetch_swap(store, org, id).await?;
    if s.status != SwapStatus::Accepted {
        return Err(Error::Conflict("swap has not been accepted".into()));
    }
    let mine = fetch_shift(store, org, s.requester_shift_id).await?;
    let theirs = fetch_shift(store, org, s.target_shift_id).await?;
    if !is_qualified(store, actor, s.requester_worker_id, &theirs).await?
        || !is_qualified(store, actor, s.target_worker_id, &mine).await?
    {
        return Err(not_qualified());
    }
    let mut tx = store.begin().await?;
    let mut s = load_swap(&mut tx, org, id).await?;
    if s.status != SwapStatus::Accepted {
        return Err(Error::Conflict("swap has not been accepted".into()));
    }
    let mine = load_shift(&mut tx, org, s.requester_shift_id).await?;
    let theirs = load_shift(&mut tx, org, s.target_shift_id).await?;
    let t = now();
    ensure_swappable(&mine, t)?;
    ensure_swappable(&theirs, t)?;
    let still_on =
        |a: Option<Assignment>| a.is_some_and(|a| a.status == AssignmentStatus::Assigned);
    if !still_on(assignment_row(&mut tx, org, mine.id, s.requester_worker_id).await?)
        || !still_on(assignment_row(&mut tx, org, theirs.id, s.target_worker_id).await?)
    {
        return Err(Error::Conflict(
            "a worker is no longer assigned to a swapped shift".into(),
        ));
    }
    set_assignment_status(
        &mut tx,
        actor,
        mine.id,
        s.requester_worker_id,
        AssignmentStatus::Removed,
        "swap_release",
    )
    .await?;
    set_assignment_status(
        &mut tx,
        actor,
        theirs.id,
        s.target_worker_id,
        AssignmentStatus::Removed,
        "swap_release",
    )
    .await?;
    assign_in_tx(
        &mut tx,
        &store.crypto,
        actor,
        theirs.id,
        s.requester_worker_id,
        AssignmentStatus::Assigned,
    )
    .await?;
    assign_in_tx(
        &mut tx,
        &store.crypto,
        actor,
        mine.id,
        s.target_worker_id,
        AssignmentStatus::Assigned,
    )
    .await?;
    let before = s.clone();
    s.status = SwapStatus::Completed;
    s.decided_by = Some(actor.user_id);
    s.completed_at = Some(t);
    s.updated_at = t;
    write_swap(&mut tx, &s).await?;
    audit::record(
        &mut tx,
        actor,
        "approve",
        SHIFT_SWAP,
        id,
        Some(&before),
        Some(&s),
    )
    .await?;
    emit(
        &mut tx,
        org,
        "shift.swapped",
        json!({
            "swap_id": id,
            "requester_shift_id": mine.id,
            "target_shift_id": theirs.id,
            "requester_worker_id": s.requester_worker_id,
            "target_worker_id": s.target_worker_id,
        }),
    )
    .await?;
    for worker in [s.requester_worker_id, s.target_worker_id] {
        notify_worker(
            &mut tx,
            org,
            worker,
            "shift.swapped",
            "Shift swap approved",
            "Your shift swap was approved and your shifts have changed.",
        )
        .await?;
    }
    tx.commit().await.map_err(db_err)?;
    Ok(s)
}

/// Either worker cancels a swap that is not yet completed.
pub async fn cancel_swap(store: &Store, actor: &Actor, id: Uuid) -> Result<ShiftSwap> {
    let org = actor.organization_id;
    let mut tx = store.begin().await?;
    let mut s = load_swap(&mut tx, org, id).await?;
    let other = if actor.is_self(s.requester_worker_id) {
        s.target_worker_id
    } else if actor.is_self(s.target_worker_id) {
        s.requester_worker_id
    } else {
        return Err(Error::Forbidden(
            "only the two workers in a swap can cancel it".into(),
        ));
    };
    if !matches!(s.status, SwapStatus::Proposed | SwapStatus::Accepted) {
        return Err(Error::Conflict(
            "swap is already completed or cancelled".into(),
        ));
    }
    let before = s.clone();
    s.status = SwapStatus::Cancelled;
    s.updated_at = now();
    write_swap(&mut tx, &s).await?;
    audit::record(
        &mut tx,
        actor,
        "cancel",
        SHIFT_SWAP,
        id,
        Some(&before),
        Some(&s),
    )
    .await?;
    notify_worker(
        &mut tx,
        org,
        other,
        "shift.swap_cancelled",
        "Swap cancelled",
        "A shift swap you were part of was cancelled.",
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(s)
}

/// Swaps, newest first. Schedule readers see every swap; other users see the ones they are part of.
pub async fn list_swaps(
    store: &Store,
    actor: &Actor,
    filter: &ShiftSwapFilter,
) -> Result<Vec<ShiftSwap>> {
    let scope = if actor.has(Permission::SchedulesRead) {
        None
    } else {
        Some(own_worker(actor)?)
    };
    let status = filter.status.map(SwapStatus::as_str);
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    sqlx::query_as::<_, SwapRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {SWAP_COLS} FROM shift_swaps
         WHERE organization_id = ? AND (? IS NULL OR status = ?)
         AND (? IS NULL OR requester_worker_id = ? OR target_worker_id = ?)
         ORDER BY created_at, id"
    )))
    .bind(actor.organization_id)
    .bind(status)
    .bind(status)
    .bind(scope)
    .bind(scope)
    .bind(scope)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?
    .into_iter()
    .map(ShiftSwap::try_from)
    .collect()
}

// ---------- contractor offers ----------

/// A manager offers a published shift to specific contractors. Each becomes `offered` (no slot is used until
/// they accept). Each contractor must be qualified. Emits `shift.assigned` per offer and notifies each contractor.
pub async fn offer_shift(
    store: &Store,
    actor: &Actor,
    shift_id: Uuid,
    input: OfferInput,
) -> Result<Vec<Assignment>> {
    actor.require(Permission::SchedulesWrite)?;
    validate_offer_input(&input)?;
    let org = actor.organization_id;
    let mut ids = Vec::new();
    for id in &input.worker_ids {
        if !ids.contains(id) {
            ids.push(*id);
        }
    }
    let shift = fetch_shift(store, org, shift_id).await?;
    ensure_open(&shift, now())?;
    for id in &ids {
        let info = {
            let mut conn = store.pool.acquire().await.map_err(db_err)?;
            worker_info(&mut conn, org, *id).await?
        };
        let Some(info) = info else {
            return Err(field_error(
                "worker_ids",
                "contains a worker that does not exist",
            ));
        };
        if info.worker_type != WorkerType::Contractor {
            return Err(field_error("worker_ids", "must be contractors"));
        }
        if matches!(info.status, WorkerStatus::Terminated) {
            return Err(field_error("worker_ids", "contains a terminated worker"));
        }
        if !is_qualified(store, actor, *id, &shift).await? {
            return Err(field_error(
                "worker_ids",
                "contains a worker who is not qualified for this shift",
            ));
        }
    }
    let mut tx = store.begin().await?;
    let shift = load_shift(&mut tx, org, shift_id).await?;
    ensure_open(&shift, now())?;
    let mut out = Vec::with_capacity(ids.len());
    for id in ids {
        out.push(
            assign_in_tx(
                &mut tx,
                &store.crypto,
                actor,
                shift_id,
                id,
                AssignmentStatus::Offered,
            )
            .await?,
        );
        notify_worker(
            &mut tx,
            org,
            id,
            "shift.offered",
            "Shift offered",
            "You have been offered a shift.",
        )
        .await?;
    }
    tx.commit().await.map_err(db_err)?;
    Ok(out)
}

/// The contractor accepts their offer. Takes a slot (`Conflict` when the shift is full).
pub async fn accept_offer(store: &Store, actor: &Actor, shift_id: Uuid) -> Result<Assignment> {
    let worker_id = own_worker(actor)?;
    let org = actor.organization_id;
    let shift = fetch_shift(store, org, shift_id).await?;
    if !is_qualified(store, actor, worker_id, &shift).await? {
        return Err(not_qualified());
    }
    let mut tx = store.begin().await?;
    let shift = load_shift(&mut tx, org, shift_id).await?;
    ensure_open(&shift, now())?;
    if !assignment_row(&mut tx, org, shift_id, worker_id)
        .await?
        .is_some_and(|a| a.status == AssignmentStatus::Offered)
    {
        return Err(Error::NotFound(SHIFT_OFFER));
    }
    let a = assign_in_tx(
        &mut tx,
        &store.crypto,
        actor,
        shift_id,
        worker_id,
        AssignmentStatus::Assigned,
    )
    .await?;
    notify_managers(
        &mut tx,
        org,
        "shift.offer_accepted",
        "Offer accepted",
        "A contractor accepted a shift offer.",
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(a)
}

/// The contractor declines their offer. The slot stays open.
pub async fn decline_offer(store: &Store, actor: &Actor, shift_id: Uuid) -> Result<Assignment> {
    let worker_id = own_worker(actor)?;
    let org = actor.organization_id;
    let mut tx = store.begin().await?;
    if !assignment_row(&mut tx, org, shift_id, worker_id)
        .await?
        .is_some_and(|a| a.status == AssignmentStatus::Offered)
    {
        return Err(Error::NotFound(SHIFT_OFFER));
    }
    let a = set_assignment_status(
        &mut tx,
        actor,
        shift_id,
        worker_id,
        AssignmentStatus::Declined,
        "decline_offer",
    )
    .await?;
    notify_managers(
        &mut tx,
        org,
        "shift.offer_declined",
        "Offer declined",
        "A contractor declined a shift offer.",
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(a)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agreements::create_agreement;
    use crate::organization::{create_legal_employer, create_work_location};
    use crate::roles::create_job_role;
    use crate::scheduling::{create_shift, publish_shifts};
    use crate::testing::{actor_with, bootstrap, setup};
    use crate::users::{NewUser, authenticate, create_token, create_user};
    use crate::workers::create_worker;
    use chrono::{Duration, TimeZone};
    use hrms_core::agreements::{NewAgreement, PayBasis, PayLineInput};
    use hrms_core::auth::{AccessRole, ActorType};
    use hrms_core::money::Cents;
    use hrms_core::organization::{Address, NewLegalEmployer, NewWorkLocation};
    use hrms_core::roles::{Eeo1Category, NewJobRole, PayBasis as RolePayBasis, WorkerEligibility};
    use hrms_core::scheduling::NewShift;
    use hrms_core::workers::{ContractorEntity, FlsaStatus, NewWorker, WorkerStatus, WorkerType};

    fn addr() -> Address {
        Address {
            line1: "1 Main St".into(),
            line2: None,
            city: "Orlando".into(),
            state: "FL".into(),
            postal_code: "32801".into(),
        }
    }

    fn hourly(role: Option<Uuid>) -> PayLineInput {
        PayLineInput {
            role_id: role,
            basis: PayBasis::Hourly,
            amount: Cents(2000),
            unit_label: None,
            commission_bps: None,
            commission_base: None,
            draw: None,
            overtime_eligible: false,
            description: None,
        }
    }

    struct Fixture {
        store: Store,
        owner: Actor,
        employer: Uuid,
        location: Uuid,
        server: Uuid,
        bartender: Uuid,
    }

    /// Owner, one employer, one New York location and two roles (Server, Bartender).
    async fn fixture() -> Fixture {
        let (store, owner) = setup().await;
        let employer = create_legal_employer(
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
        let location = create_work_location(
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
        let role = |name: &str| NewJobRole {
            name: name.into(),
            description: None,
            default_pay_basis: RolePayBasis::PerShift,
            default_rate: Some(Cents(10000)),
            eligibility: WorkerEligibility::Both,
            workers_comp_code: None,
            eeo1_category: Some(Eeo1Category::ServiceWorkers),
            flsa_exempt_eligible: None,
        };
        let server = create_job_role(&store, &owner, role("Server"))
            .await
            .unwrap();
        let bartender = create_job_role(&store, &owner, role("Bartender"))
            .await
            .unwrap();
        Fixture {
            store,
            owner,
            employer: employer.id,
            location: location.id,
            server: server.id,
            bartender: bartender.id,
        }
    }

    impl Fixture {
        /// A worker of the given type and status, with a linked user account, and an agreement with `lines`.
        async fn worker(
            &self,
            first: &str,
            worker_type: WorkerType,
            status: &str,
            lines: Vec<PayLineInput>,
        ) -> (Uuid, Actor) {
            let contractor = matches!(worker_type, WorkerType::Contractor);
            let w = create_worker(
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
                    worker_type,
                    status: WorkerStatus::Candidate,
                    legal_employer_id: self.employer,
                    home_location_id: None,
                    department_id: None,
                    manager_id: None,
                    flsa_status: if contractor {
                        None
                    } else {
                        Some(FlsaStatus::NonExempt)
                    },
                    contractor_entity: if contractor {
                        Some(ContractorEntity::Individual)
                    } else {
                        None
                    },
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
            if !lines.is_empty() {
                create_agreement(
                    &self.store,
                    &self.owner,
                    w.id,
                    NewAgreement {
                        effective_date: NaiveDate::from_ymd_opt(2025, 1, 1).unwrap(),
                        lines,
                        notes: None,
                    },
                )
                .await
                .unwrap();
            }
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
            let t = create_token(&self.store, &self.owner, u.id, "test", ActorType::User)
                .await
                .unwrap();
            (w.id, authenticate(&self.store, &t).await.unwrap())
        }

        /// A published shift at 14:00 UTC on 2030-03-10 (09:00 New York) with the given fill and headcount.
        async fn published(&self, fill: FillMethod, headcount: i32, role: Uuid) -> Shift {
            let start = Utc.with_ymd_and_hms(2030, 3, 10, 14, 0, 0).unwrap();
            self.shift_at(start, fill, headcount, role).await
        }

        async fn shift_at(
            &self,
            start: DateTime<Utc>,
            fill: FillMethod,
            headcount: i32,
            role: Uuid,
        ) -> Shift {
            let s = create_shift(
                &self.store,
                &self.owner,
                NewShift {
                    event_id: None,
                    location_id: self.location,
                    role_id: role,
                    starts_at: start,
                    ends_at: start + Duration::hours(6),
                    unpaid_break_minutes: Some(0),
                    headcount: Some(headcount),
                    fill_method: Some(fill),
                    pay_override: None,
                    notes: None,
                },
            )
            .await
            .unwrap();
            publish_shifts(&self.store, &self.owner, &[s.id])
                .await
                .unwrap();
            s
        }
    }

    /// Runs a `SELECT COUNT(*)` with one id bound.
    async fn count(store: &Store, sql: &str, id: Uuid) -> i64 {
        sqlx::query_as::<_, (i64,)>(sqlx::AssertSqlSafe(sql.to_string()))
            .bind(id)
            .fetch_one(&store.pool)
            .await
            .unwrap()
            .0
    }

    async fn webhook_count(store: &Store, event: &str) -> i64 {
        sqlx::query_as::<_, (i64,)>("SELECT COUNT(*) FROM webhook_events WHERE event = ?")
            .bind(event)
            .fetch_one(&store.pool)
            .await
            .unwrap()
            .0
    }

    fn fields<T: std::fmt::Debug>(r: Result<T>) -> Vec<String> {
        match r {
            Err(Error::Validation(e)) => e.into_iter().map(|f| f.field).collect(),
            other => panic!("expected validation error, got {other:?}"),
        }
    }

    fn is_conflict<T: std::fmt::Debug>(r: Result<T>) -> bool {
        matches!(r, Err(Error::Conflict(_)))
    }

    #[tokio::test]
    async fn board_shows_only_qualified_shifts_and_hides_claimed_ones() {
        let f = fixture().await;
        let (_, ana) = f
            .worker("Ana", WorkerType::Employee, "active", vec![hourly(None)])
            .await;
        let (_, bo) = f
            .worker(
                "Bo",
                WorkerType::Employee,
                "active",
                vec![hourly(Some(f.bartender))],
            )
            .await;
        let shift = f.published(FillMethod::Claim, 1, f.server).await;
        let assign_only = f.published(FillMethod::Assign, 1, f.server).await;

        let board = my_board(&f.store, &ana).await.unwrap();
        assert_eq!(board.len(), 1);
        assert_eq!(board[0].shift.id, shift.id);
        assert_eq!(board[0].action, BoardAction::Claim);
        assert_eq!(board[0].open_slots, 1);
        assert!(board.iter().all(|i| i.shift.id != assign_only.id));
        // Bo holds only a Bartender line, so no Server shift is on the board.
        assert!(my_board(&f.store, &bo).await.unwrap().is_empty());

        claim(&f.store, &ana, shift.id).await.unwrap();
        assert!(my_board(&f.store, &ana).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn board_hides_terminated_workers_and_unlinked_accounts() {
        let f = fixture().await;
        let (_, gone) = f
            .worker(
                "Gone",
                WorkerType::Employee,
                "terminated",
                vec![hourly(None)],
            )
            .await;
        f.published(FillMethod::Claim, 1, f.server).await;
        assert!(my_board(&f.store, &gone).await.unwrap().is_empty());
        assert!(my_board(&f.store, &f.owner).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn two_claims_for_the_last_slot_second_is_conflict() {
        let f = fixture().await;
        let (_, ana) = f
            .worker("Ana", WorkerType::Employee, "active", vec![hourly(None)])
            .await;
        let (_, bo) = f
            .worker("Bo", WorkerType::Employee, "active", vec![hourly(None)])
            .await;
        let shift = f.published(FillMethod::Claim, 1, f.server).await;
        let a = claim(&f.store, &ana, shift.id).await.unwrap();
        assert_eq!(a.status, AssignmentStatus::Assigned);
        let second = claim(&f.store, &bo, shift.id).await;
        assert!(is_conflict(second));
        assert_eq!(webhook_count(&f.store, "shift.claimed").await, 1);
    }

    #[tokio::test]
    async fn claim_rules_check_fill_method_qualification_and_permission() {
        let f = fixture().await;
        let (_, ana) = f
            .worker("Ana", WorkerType::Employee, "active", vec![hourly(None)])
            .await;
        let (_, bo) = f
            .worker(
                "Bo",
                WorkerType::Employee,
                "active",
                vec![hourly(Some(f.bartender))],
            )
            .await;
        let request_shift = f.published(FillMethod::Request, 1, f.server).await;
        assert!(is_conflict(claim(&f.store, &ana, request_shift.id).await));
        let claim_shift = f.published(FillMethod::Claim, 1, f.server).await;
        assert_eq!(
            fields(claim(&f.store, &bo, claim_shift.id).await),
            ["shift_id"]
        );
        // A manager has no worker link, so cannot claim for anyone.
        let manager = actor_with(&f.store, &f.owner, &[AccessRole::Manager]).await;
        assert!(matches!(
            claim(&f.store, &manager, claim_shift.id).await,
            Err(Error::Forbidden(_))
        ));
        // Another organization in the same store cannot see the shift.
        let b = bootstrap(&f.store).await;
        let other_owner = authenticate(&f.store, &b.token).await.unwrap();
        let other_manager = actor_with(&f.store, &other_owner, &[AccessRole::Manager]).await;
        let res = offer_shift(
            &f.store,
            &other_manager,
            claim_shift.id,
            OfferInput {
                worker_ids: vec![Uuid::now_v7()],
            },
        )
        .await;
        assert!(matches!(res, Err(Error::NotFound(_))));
    }

    #[tokio::test]
    async fn request_then_approve_assigns_and_decline_leaves_slot_open() {
        let f = fixture().await;
        let (ana_id, ana) = f
            .worker("Ana", WorkerType::Employee, "active", vec![hourly(None)])
            .await;
        let (_, bo) = f
            .worker("Bo", WorkerType::Employee, "active", vec![hourly(None)])
            .await;
        let manager = actor_with(&f.store, &f.owner, &[AccessRole::Manager]).await;
        let shift = f.published(FillMethod::Request, 1, f.server).await;

        let req = request_shift(&f.store, &ana, shift.id).await.unwrap();
        assert_eq!(req.status, RequestStatus::Pending);
        assert!(is_conflict(request_shift(&f.store, &ana, shift.id).await));
        assert_eq!(
            list_requests(
                &f.store,
                &manager,
                &ShiftRequestFilter {
                    status: Some(RequestStatus::Pending)
                }
            )
            .await
            .unwrap()
            .len(),
            1
        );
        // Workers only see their own requests.
        assert_eq!(
            list_requests(&f.store, &bo, &ShiftRequestFilter::default())
                .await
                .unwrap()
                .len(),
            0
        );
        // Only schedule managers decide requests.
        assert!(matches!(
            approve_request(&f.store, &ana, req.id).await,
            Err(Error::Forbidden(_))
        ));
        assert!(matches!(
            decline_request(&f.store, &ana, req.id).await,
            Err(Error::Forbidden(_))
        ));

        let a = approve_request(&f.store, &manager, req.id).await.unwrap();
        assert_eq!(a.worker_id, ana_id);
        assert_eq!(a.status, AssignmentStatus::Assigned);
        assert!(is_conflict(
            approve_request(&f.store, &manager, req.id).await
        ));

        // A second request on a full shift cannot be approved.
        let other_shift = f.published(FillMethod::Request, 1, f.server).await;
        let bo_req = request_shift(&f.store, &bo, other_shift.id).await.unwrap();
        let declined = decline_request(&f.store, &manager, bo_req.id)
            .await
            .unwrap();
        assert_eq!(declined.status, RequestStatus::Declined);
        assert_eq!(notifications_for(&f.store, bo.user_id).await, 1);
        assert_eq!(
            count(
                &f.store,
                "SELECT COUNT(*) FROM shift_assignments WHERE shift_id = ? AND status = 'assigned'",
                other_shift.id
            )
            .await,
            0
        );

        // Withdraw by the worker: a fresh pending request can be withdrawn.
        let again = request_shift(&f.store, &bo, other_shift.id).await.unwrap();
        assert!(matches!(
            withdraw_request(&f.store, &ana, again.id).await,
            Err(Error::Forbidden(_))
        ));
        let w = withdraw_request(&f.store, &bo, again.id).await.unwrap();
        assert_eq!(w.status, RequestStatus::Withdrawn);
        assert!(is_conflict(withdraw_request(&f.store, &bo, again.id).await));
    }

    #[tokio::test]
    async fn approving_a_request_for_a_full_shift_is_conflict() {
        let f = fixture().await;
        let (_, ana) = f
            .worker("Ana", WorkerType::Employee, "active", vec![hourly(None)])
            .await;
        let (_, bo) = f
            .worker("Bo", WorkerType::Employee, "active", vec![hourly(None)])
            .await;
        let manager = actor_with(&f.store, &f.owner, &[AccessRole::Manager]).await;
        let shift = f.published(FillMethod::Request, 1, f.server).await;
        let r1 = request_shift(&f.store, &ana, shift.id).await.unwrap();
        let r2 = request_shift(&f.store, &bo, shift.id).await.unwrap();
        approve_request(&f.store, &manager, r1.id).await.unwrap();
        assert!(is_conflict(
            approve_request(&f.store, &manager, r2.id).await
        ));
        let still = list_requests(
            &f.store,
            &manager,
            &ShiftRequestFilter {
                status: Some(RequestStatus::Pending),
            },
        )
        .await
        .unwrap();
        assert_eq!(still.len(), 1);
    }

    #[tokio::test]
    async fn drop_then_take_swaps_the_assignment() {
        let f = fixture().await;
        let (_, ana) = f
            .worker("Ana", WorkerType::Employee, "active", vec![hourly(None)])
            .await;
        let (bo_id, bo) = f
            .worker("Bo", WorkerType::Employee, "active", vec![hourly(None)])
            .await;
        let shift = f.published(FillMethod::Claim, 1, f.server).await;
        claim(&f.store, &ana, shift.id).await.unwrap();

        // Ana cannot drop twice or take her own drop.
        let d = drop_shift(&f.store, &ana, shift.id).await.unwrap();
        assert_eq!(d.status, DropStatus::Open);
        assert!(is_conflict(drop_shift(&f.store, &ana, shift.id).await));
        let board = my_board(&f.store, &bo).await.unwrap();
        let item = board
            .iter()
            .find(|i| i.shift.id == shift.id)
            .expect("dropped shift on board");
        assert_eq!(item.action, BoardAction::Take);
        assert_eq!(item.drop_id, Some(d.id));
        assert!(is_conflict(take_drop(&f.store, &ana, d.id).await));

        let a = take_drop(&f.store, &bo, d.id).await.unwrap();
        assert_eq!(a.worker_id, bo_id);
        assert_eq!(a.status, AssignmentStatus::Assigned);
        assert_eq!(
            count(
                &f.store,
                "SELECT COUNT(*) FROM shift_assignments WHERE shift_id = ? AND status = 'dropped'",
                shift.id
            )
            .await,
            1
        );
        assert!(is_conflict(take_drop(&f.store, &bo, d.id).await));
        assert!(
            my_board(&f.store, &bo)
                .await
                .unwrap()
                .iter()
                .all(|i| i.shift.id != shift.id)
        );
    }

    #[tokio::test]
    async fn drop_cancel_keeps_the_worker_assigned() {
        let f = fixture().await;
        let (_, ana) = f
            .worker("Ana", WorkerType::Employee, "active", vec![hourly(None)])
            .await;
        let (_, bo) = f
            .worker("Bo", WorkerType::Employee, "active", vec![hourly(None)])
            .await;
        let shift = f.published(FillMethod::Claim, 1, f.server).await;
        claim(&f.store, &ana, shift.id).await.unwrap();
        let d = drop_shift(&f.store, &ana, shift.id).await.unwrap();
        assert!(matches!(
            cancel_drop(&f.store, &bo, d.id).await,
            Err(Error::Forbidden(_))
        ));
        let c = cancel_drop(&f.store, &ana, d.id).await.unwrap();
        assert_eq!(c.status, DropStatus::Cancelled);
        assert!(is_conflict(take_drop(&f.store, &bo, d.id).await));
        assert!(my_board(&f.store, &bo).await.unwrap().is_empty());
        assert_eq!(
            count(
                &f.store,
                "SELECT COUNT(*) FROM shift_assignments WHERE shift_id = ? AND status = 'assigned'",
                shift.id
            )
            .await,
            1
        );
    }

    #[tokio::test]
    async fn drop_inside_two_hours_is_conflict() {
        let f = fixture().await;
        let (_, ana) = f
            .worker("Ana", WorkerType::Employee, "active", vec![hourly(None)])
            .await;
        let soon = Utc::now() + Duration::minutes(90);
        let shift = f.shift_at(soon, FillMethod::Claim, 1, f.server).await;
        // Assign directly: the claim cutoff is not what this test checks.
        let mut tx = f.store.begin().await.unwrap();
        assign_in_tx(
            &mut tx,
            &f.store.crypto,
            &f.owner,
            shift.id,
            ana.worker_id.unwrap(),
            AssignmentStatus::Assigned,
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        assert!(is_conflict(drop_shift(&f.store, &ana, shift.id).await));
        assert_eq!(
            count(
                &f.store,
                "SELECT COUNT(*) FROM shift_drops WHERE shift_id = ?",
                shift.id
            )
            .await,
            0
        );
    }

    #[tokio::test]
    async fn unqualified_take_is_validation_error() {
        let f = fixture().await;
        let (_, ana) = f
            .worker("Ana", WorkerType::Employee, "active", vec![hourly(None)])
            .await;
        let (_, bo) = f
            .worker(
                "Bo",
                WorkerType::Employee,
                "active",
                vec![hourly(Some(f.bartender))],
            )
            .await;
        let shift = f.published(FillMethod::Claim, 1, f.server).await;
        claim(&f.store, &ana, shift.id).await.unwrap();
        let d = drop_shift(&f.store, &ana, shift.id).await.unwrap();
        assert_eq!(fields(take_drop(&f.store, &bo, d.id).await), ["shift_id"]);
        assert_eq!(
            count(
                &f.store,
                "SELECT COUNT(*) FROM shift_drops WHERE id = ? AND status = 'open'",
                d.id
            )
            .await,
            1
        );
    }

    #[tokio::test]
    async fn swap_full_flow_and_cancel() {
        let f = fixture().await;
        let (ana_id, ana) = f
            .worker("Ana", WorkerType::Employee, "active", vec![hourly(None)])
            .await;
        let (bo_id, bo) = f
            .worker("Bo", WorkerType::Employee, "active", vec![hourly(None)])
            .await;
        let manager = actor_with(&f.store, &f.owner, &[AccessRole::Manager]).await;
        let x = f.published(FillMethod::Assign, 1, f.server).await;
        let y = f
            .shift_at(
                Utc.with_ymd_and_hms(2030, 3, 11, 14, 0, 0).unwrap(),
                FillMethod::Assign,
                1,
                f.server,
            )
            .await;
        for (shift, w) in [(&x, ana_id), (&y, bo_id)] {
            let mut tx = f.store.begin().await.unwrap();
            assign_in_tx(
                &mut tx,
                &f.store.crypto,
                &f.owner,
                shift.id,
                w,
                AssignmentStatus::Assigned,
            )
            .await
            .unwrap();
            tx.commit().await.unwrap();
        }

        let input = ShiftSwapInput {
            my_shift_id: x.id,
            their_shift_id: y.id,
        };
        let s = propose_swap(&f.store, &ana, input.clone()).await.unwrap();
        assert_eq!(s.status, SwapStatus::Proposed);
        assert_eq!(s.target_worker_id, bo_id);
        // A shift already in an open swap cannot join another.
        assert!(is_conflict(
            propose_swap(&f.store, &ana, input.clone()).await
        ));
        // Approval needs acceptance first; only the target accepts.
        assert!(is_conflict(approve_swap(&f.store, &manager, s.id).await));
        assert!(matches!(
            accept_swap(&f.store, &ana, s.id).await,
            Err(Error::Forbidden(_))
        ));
        let accepted = accept_swap(&f.store, &bo, s.id).await.unwrap();
        assert_eq!(accepted.status, SwapStatus::Accepted);
        assert!(matches!(
            approve_swap(&f.store, &ana, s.id).await,
            Err(Error::Forbidden(_))
        ));

        let done = approve_swap(&f.store, &manager, s.id).await.unwrap();
        assert_eq!(done.status, SwapStatus::Completed);
        assert_eq!(count(&f.store, "SELECT COUNT(*) FROM shift_assignments WHERE shift_id = ? AND worker_id = ? AND status = 'assigned'", x.id).await, 0);
        assert_eq!(count(&f.store, "SELECT COUNT(*) FROM shift_assignments WHERE shift_id = ? AND worker_id = ? AND status = 'assigned'", x.id).await, 0);
        assert_eq!(count(&f.store, "SELECT COUNT(*) FROM shift_assignments WHERE shift_id = ? AND worker_id = ? AND status = 'assigned'", y.id).await, 0);
        // Each worker now holds the other's shift; the original rows are removed.
        assert_eq!(held_by(&f.store, x.id, ana_id).await, 0);
        assert_eq!(held_by(&f.store, x.id, bo_id).await, 1);
        assert_eq!(held_by(&f.store, y.id, bo_id).await, 0);
        assert_eq!(held_by(&f.store, y.id, ana_id).await, 1);
        assert_eq!(webhook_count(&f.store, "shift.swapped").await, 1);
        assert!(is_conflict(cancel_swap(&f.store, &ana, s.id).await));

        // A second swap, now between Ana (who holds y after the exchange) and Bo (who holds z).
        // Bo cancels it before any approval.
        let z = f
            .shift_at(
                Utc.with_ymd_and_hms(2030, 3, 12, 14, 0, 0).unwrap(),
                FillMethod::Assign,
                1,
                f.server,
            )
            .await;
        let mut tx = f.store.begin().await.unwrap();
        assign_in_tx(
            &mut tx,
            &f.store.crypto,
            &f.owner,
            z.id,
            bo_id,
            AssignmentStatus::Assigned,
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        let s2 = propose_swap(
            &f.store,
            &ana,
            ShiftSwapInput {
                my_shift_id: y.id,
                their_shift_id: z.id,
            },
        )
        .await
        .unwrap();
        assert_eq!(s2.target_worker_id, bo_id);
        let c = cancel_swap(&f.store, &bo, s2.id).await.unwrap();
        assert_eq!(c.status, SwapStatus::Cancelled);
        assert!(matches!(
            cancel_swap(&f.store, &manager, s2.id).await,
            Err(Error::Forbidden(_))
        ));
        assert!(is_conflict(cancel_swap(&f.store, &bo, s2.id).await));
    }

    #[tokio::test]
    async fn swap_validation_and_ownership() {
        let f = fixture().await;
        let (ana_id, ana) = f
            .worker("Ana", WorkerType::Employee, "active", vec![hourly(None)])
            .await;
        let (_, bo) = f
            .worker("Bo", WorkerType::Employee, "active", vec![hourly(None)])
            .await;
        let x = f.published(FillMethod::Assign, 1, f.server).await;
        let y = f
            .shift_at(
                Utc.with_ymd_and_hms(2030, 3, 11, 14, 0, 0).unwrap(),
                FillMethod::Assign,
                1,
                f.server,
            )
            .await;
        let mut tx = f.store.begin().await.unwrap();
        assign_in_tx(
            &mut tx,
            &f.store.crypto,
            &f.owner,
            x.id,
            ana_id,
            AssignmentStatus::Assigned,
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        // Same shift twice.
        assert_eq!(
            fields(
                propose_swap(
                    &f.store,
                    &ana,
                    ShiftSwapInput {
                        my_shift_id: x.id,
                        their_shift_id: x.id
                    }
                )
                .await
            ),
            ["their_shift_id"]
        );
        // Bo does not hold X, so cannot propose giving it away.
        assert!(is_conflict(
            propose_swap(
                &f.store,
                &bo,
                ShiftSwapInput {
                    my_shift_id: x.id,
                    their_shift_id: y.id
                }
            )
            .await
        ));
        // Their shift has no worker.
        assert!(is_conflict(
            propose_swap(
                &f.store,
                &ana,
                ShiftSwapInput {
                    my_shift_id: x.id,
                    their_shift_id: y.id
                }
            )
            .await
        ));
        assert!(matches!(
            cancel_swap(&f.store, &bo, Uuid::now_v7()).await,
            Err(Error::NotFound(_))
        ));
    }

    #[tokio::test]
    async fn contractor_offer_accept_and_decline() {
        let f = fixture().await;
        let (c1, c1_actor) = f
            .worker("Cal", WorkerType::Contractor, "active", vec![hourly(None)])
            .await;
        let (c2, c2_actor) = f
            .worker("Dee", WorkerType::Contractor, "active", vec![hourly(None)])
            .await;
        let (emp, _) = f
            .worker("Eve", WorkerType::Employee, "active", vec![hourly(None)])
            .await;
        let manager = actor_with(&f.store, &f.owner, &[AccessRole::Manager]).await;
        let shift = f.published(FillMethod::Assign, 1, f.server).await;

        // Employees cannot be offered gigs; a manager cannot offer without SchedulesWrite.
        assert_eq!(
            fields(
                offer_shift(
                    &f.store,
                    &manager,
                    shift.id,
                    OfferInput {
                        worker_ids: vec![emp]
                    }
                )
                .await
            ),
            ["worker_ids"]
        );
        assert!(matches!(
            offer_shift(
                &f.store,
                &c1_actor,
                shift.id,
                OfferInput {
                    worker_ids: vec![c1]
                }
            )
            .await,
            Err(Error::Forbidden(_))
        ));
        assert_eq!(c2, c2_actor.worker_id.unwrap());

        let offers = offer_shift(
            &f.store,
            &manager,
            shift.id,
            OfferInput {
                worker_ids: vec![c1, c2],
            },
        )
        .await
        .unwrap();
        assert_eq!(offers.len(), 2);
        assert!(offers.iter().all(|a| a.status == AssignmentStatus::Offered));
        // Offers do not use up the slot: the view counts assigned workers only.
        assert_eq!(
            count(
                &f.store,
                "SELECT COUNT(*) FROM shift_assignments WHERE shift_id = ? AND status = 'assigned'",
                shift.id
            )
            .await,
            0
        );

        let declined = decline_offer(&f.store, &c2_actor, shift.id).await.unwrap();
        assert_eq!(declined.status, AssignmentStatus::Declined);
        assert!(matches!(
            accept_offer(&f.store, &c2_actor, shift.id).await,
            Err(Error::NotFound(_))
        ));

        // Offer a third contractor while the slot is still open, then let Cal take it.
        let (c3, c3_actor) = f
            .worker("Fay", WorkerType::Contractor, "active", vec![hourly(None)])
            .await;
        offer_shift(
            &f.store,
            &manager,
            shift.id,
            OfferInput {
                worker_ids: vec![c3],
            },
        )
        .await
        .unwrap();
        let accepted = accept_offer(&f.store, &c1_actor, shift.id).await.unwrap();
        assert_eq!(accepted.status, AssignmentStatus::Assigned);
        assert_eq!(accepted.worker_id, c1);
        // The slot is now full, so Fay's pending offer cannot be accepted.
        assert!(is_conflict(
            accept_offer(&f.store, &c3_actor, shift.id).await
        ));
        // New offers to a full shift are refused too.
        assert!(is_conflict(
            offer_shift(
                &f.store,
                &manager,
                shift.id,
                OfferInput {
                    worker_ids: vec![c2]
                }
            )
            .await
        ));
    }

    #[tokio::test]
    async fn offers_skip_terminated_and_unqualified_contractors() {
        let f = fixture().await;
        let (gone, _) = f
            .worker(
                "Gus",
                WorkerType::Contractor,
                "terminated",
                vec![hourly(None)],
            )
            .await;
        let (bar, _) = f
            .worker(
                "Bea",
                WorkerType::Contractor,
                "active",
                vec![hourly(Some(f.bartender))],
            )
            .await;
        let manager = actor_with(&f.store, &f.owner, &[AccessRole::Manager]).await;
        let shift = f.published(FillMethod::Assign, 1, f.server).await;
        assert_eq!(
            fields(
                offer_shift(
                    &f.store,
                    &manager,
                    shift.id,
                    OfferInput {
                        worker_ids: vec![gone]
                    }
                )
                .await
            ),
            ["worker_ids"]
        );
        assert_eq!(
            fields(
                offer_shift(
                    &f.store,
                    &manager,
                    shift.id,
                    OfferInput {
                        worker_ids: vec![bar]
                    }
                )
                .await
            ),
            ["worker_ids"]
        );
        assert_eq!(
            fields(
                offer_shift(
                    &f.store,
                    &manager,
                    shift.id,
                    OfferInput { worker_ids: vec![] }
                )
                .await
            ),
            ["worker_ids"]
        );
    }

    #[tokio::test]
    async fn board_items_carry_role_location_and_event_names() {
        let f = fixture().await;
        let (_, ana) = f
            .worker("Ana", WorkerType::Employee, "active", vec![hourly(None)])
            .await;
        let shift = f.published(FillMethod::Claim, 1, f.server).await;

        let board = my_board(&f.store, &ana).await.unwrap();
        let item = board
            .iter()
            .find(|i| i.shift.id == shift.id)
            .expect("shift on board");
        assert_eq!(item.role_name, "Server");
        assert_eq!(item.location_name, "HQ");
        assert_eq!(item.location_time_zone, "America/New_York");
        assert_eq!(item.event_name, None);
    }

    #[tokio::test]
    async fn my_offers_lists_offered_future_shifts_for_the_contractor() {
        let f = fixture().await;
        let (c1, c1_actor) = f
            .worker("Cal", WorkerType::Contractor, "active", vec![hourly(None)])
            .await;
        let (_, other) = f
            .worker("Dee", WorkerType::Contractor, "active", vec![hourly(None)])
            .await;
        let manager = actor_with(&f.store, &f.owner, &[AccessRole::Manager]).await;
        let shift = f.published(FillMethod::Assign, 1, f.server).await;

        assert!(my_offers(&f.store, &c1_actor).await.unwrap().is_empty());
        let offered = offer_shift(
            &f.store,
            &manager,
            shift.id,
            OfferInput {
                worker_ids: vec![c1],
            },
        )
        .await
        .unwrap();
        let mine = my_offers(&f.store, &c1_actor).await.unwrap();
        assert_eq!(mine.len(), 1);
        assert_eq!(mine[0].shift.shift.id, shift.id);
        assert_eq!(mine[0].shift.role_name, "Server");
        assert_eq!(mine[0].assignment_id, offered[0].id);
        // Another contractor holds no offer; an account with no worker sees none.
        assert!(my_offers(&f.store, &other).await.unwrap().is_empty());
        assert!(my_offers(&f.store, &f.owner).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn my_drops_lists_only_own_open_drops() {
        let f = fixture().await;
        let (_, ana) = f
            .worker("Ana", WorkerType::Employee, "active", vec![hourly(None)])
            .await;
        let (_, bo) = f
            .worker("Bo", WorkerType::Employee, "active", vec![hourly(None)])
            .await;
        let soon = now() + Duration::days(2);
        let shift = f.shift_at(soon, FillMethod::Claim, 1, f.server).await;
        claim(&f.store, &ana, shift.id).await.unwrap();
        let d = drop_shift(&f.store, &ana, shift.id).await.unwrap();

        let mine = my_drops(&f.store, &ana).await.unwrap();
        assert_eq!(mine.len(), 1);
        assert_eq!(mine[0].id, d.id);
        assert!(my_drops(&f.store, &bo).await.unwrap().is_empty());

        // Once cancelled the drop is no longer open, so it drops off the list.
        cancel_drop(&f.store, &ana, d.id).await.unwrap();
        assert!(my_drops(&f.store, &ana).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn list_drops_is_open_newest_first_and_needs_schedules_read() {
        let f = fixture().await;
        let (_, ana) = f
            .worker("Ana", WorkerType::Employee, "active", vec![hourly(None)])
            .await;
        let (_, bo) = f
            .worker("Bo", WorkerType::Employee, "active", vec![hourly(None)])
            .await;
        let manager = actor_with(&f.store, &f.owner, &[AccessRole::Manager]).await;
        let soon = now() + Duration::days(2);
        let s1 = f.shift_at(soon, FillMethod::Claim, 1, f.server).await;
        let s2 = f.shift_at(soon, FillMethod::Claim, 1, f.bartender).await;
        claim(&f.store, &ana, s1.id).await.unwrap();
        claim(&f.store, &bo, s2.id).await.unwrap();
        let first = drop_shift(&f.store, &ana, s1.id).await.unwrap();
        std::thread::sleep(std::time::Duration::from_millis(5));
        let second = drop_shift(&f.store, &bo, s2.id).await.unwrap();

        let open = list_drops(
            &f.store,
            &manager,
            &ShiftDropFilter {
                status: Some(DropStatus::Open),
            },
        )
        .await
        .unwrap();
        let ids: Vec<Uuid> = open.iter().map(|d| d.id).collect();
        assert_eq!(ids, [second.id, first.id]);

        let taken = list_drops(
            &f.store,
            &manager,
            &ShiftDropFilter {
                status: Some(DropStatus::Taken),
            },
        )
        .await
        .unwrap();
        assert!(taken.is_empty());
        // Workers do not hold SchedulesRead.
        assert!(matches!(
            list_drops(&f.store, &ana, &ShiftDropFilter::default()).await,
            Err(Error::Forbidden(_))
        ));
    }

    #[tokio::test]
    async fn swap_candidates_are_same_role_single_holder_and_own_shift_only() {
        let f = fixture().await;
        let (ana_id, ana) = f
            .worker("Ana", WorkerType::Employee, "active", vec![hourly(None)])
            .await;
        let (bo_id, bo) = f
            .worker("Bo", WorkerType::Employee, "active", vec![hourly(None)])
            .await;
        let (_, cal) = f
            .worker("Cal", WorkerType::Employee, "active", vec![hourly(None)])
            .await;
        let soon = now() + Duration::days(2);
        let mine = f.shift_at(soon, FillMethod::Claim, 1, f.server).await;
        let theirs = f.shift_at(soon, FillMethod::Claim, 1, f.server).await;
        // Different role: not a candidate.
        let other_role = f.shift_at(soon, FillMethod::Claim, 1, f.bartender).await;
        claim(&f.store, &ana, mine.id).await.unwrap();
        claim(&f.store, &bo, theirs.id).await.unwrap();
        claim(&f.store, &cal, other_role.id).await.unwrap();

        let found = swap_candidates(&f.store, &ana, mine.id).await.unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].shift.shift.id, theirs.id);
        assert_eq!(found[0].worker_id, bo_id);
        assert_eq!(found[0].worker_first_name, "Bo");
        assert_ne!(found[0].worker_id, ana_id);

        // A shift the caller does not hold is not found, even if it exists.
        assert!(matches!(
            swap_candidates(&f.store, &ana, theirs.id).await,
            Err(Error::NotFound(_))
        ));
        assert!(matches!(
            swap_candidates(&f.store, &f.owner, mine.id).await,
            Err(Error::NotFound(_))
        ));
    }

    /// Rows for one worker on one shift with status `assigned`.
    async fn held_by(store: &Store, shift_id: Uuid, worker_id: Uuid) -> i64 {
        sqlx::query_as::<_, (i64,)>(
            "SELECT COUNT(*) FROM shift_assignments WHERE shift_id = ? AND worker_id = ? AND status = 'assigned'",
        )
        .bind(shift_id)
        .bind(worker_id)
        .fetch_one(&store.pool)
        .await
        .unwrap()
        .0
    }

    async fn notifications_for(store: &Store, user_id: Uuid) -> i64 {
        sqlx::query_as::<_, (i64,)>("SELECT COUNT(*) FROM notifications WHERE user_id = ?")
            .bind(user_id)
            .fetch_one(&store.pool)
            .await
            .unwrap()
            .0
    }
}
