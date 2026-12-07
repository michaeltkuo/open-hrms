//! Reports (WP-506, RPT-1..6) and the audit export (RPT-8). Read paths use the pool; every query filters by
//! `actor.organization_id`. The audit export reads inside one transaction and writes its own audit entry
//! (`audit_export`) in that transaction. Every report needs `ReportsRead`; the export also needs `AuditRead`
//! and a person (not an agent).
use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Datelike, NaiveDate, Utc};
use hrms_core::agreements::{PayBasis, PayLineInput};
use hrms_core::auth::{Actor, Permission};
use hrms_core::money::Cents;
use hrms_core::pay_runs::WeekSummary;
use hrms_core::reports::{
    GroupBy, Table, check_range, hours_value, month_end, months_in, scheduled_cost, tax_form,
    turnover_pct,
};
use hrms_core::time::{Minutes, minutes_between};
use hrms_core::time_entries::{Break, EntrySource, TimeEntry, worked_minutes};
use hrms_core::{Error, FieldError, Result};
use serde_json::{Value, json};
use sqlx::SqlitePool;
use uuid::Uuid;

use crate::Store;
use crate::audit;
use crate::db::db_err;

/// The date range and grouping of a report request. Dates are inclusive.
#[derive(Debug, Clone, Default)]
pub struct ReportQuery {
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
    /// Only the `hours` report reads this: `worker`, `role`, `location`, `event` or `period`.
    pub group_by: Option<String>,
}

/// Runs a named report: `hours`, `labor-cost`, `overtime`, `ytd-earnings`, `onboarding` or `headcount`.
/// Unknown names are `NotFound`.
pub async fn run(store: &Store, actor: &Actor, name: &str, q: &ReportQuery) -> Result<Table> {
    actor.require(Permission::ReportsRead)?;
    match name {
        "hours" => hours(store, actor, q).await,
        "labor-cost" => labor_cost(store, actor, q).await,
        "overtime" => overtime(store, actor, q).await,
        "ytd-earnings" => ytd_earnings(store, actor, q).await,
        "onboarding" => onboarding(store, actor, q).await,
        "headcount" => headcount(store, actor, q).await,
        _ => Err(Error::NotFound("report")),
    }
}

// ---------- shared loaders ----------

/// Display names for every id a report can group by. Ids are UUIDs, so one map serves all kinds.
/// Pay periods are labelled `start to end`.
async fn load_names(pool: &SqlitePool, org: Uuid) -> Result<HashMap<Uuid, String>> {
    let mut names = HashMap::new();
    let workers = sqlx::query_as::<_, (Uuid, String, String)>(
        "SELECT id, legal_first_name, legal_last_name FROM workers WHERE organization_id = ?",
    )
    .bind(org)
    .fetch_all(pool)
    .await
    .map_err(db_err)?;
    for (id, first, last) in workers {
        names.insert(id, format!("{first} {last}"));
    }
    let roles = sqlx::query_as::<_, (Uuid, String)>(
        "SELECT id, name FROM job_roles WHERE organization_id = ?",
    )
    .bind(org)
    .fetch_all(pool)
    .await
    .map_err(db_err)?;
    let locations = sqlx::query_as::<_, (Uuid, String)>(
        "SELECT id, name FROM work_locations WHERE organization_id = ?",
    )
    .bind(org)
    .fetch_all(pool)
    .await
    .map_err(db_err)?;
    let events = sqlx::query_as::<_, (Uuid, String)>(
        "SELECT id, name FROM events WHERE organization_id = ?",
    )
    .bind(org)
    .fetch_all(pool)
    .await
    .map_err(db_err)?;
    for (id, name) in roles.into_iter().chain(locations).chain(events) {
        names.insert(id, name);
    }
    let periods = sqlx::query_as::<_, (Uuid, NaiveDate, NaiveDate)>(
        "SELECT id, start_date, end_date FROM pay_periods WHERE organization_id = ?",
    )
    .bind(org)
    .fetch_all(pool)
    .await
    .map_err(db_err)?;
    for (id, start, end) in periods {
        names.insert(id, format!("{start} to {end}"));
    }
    Ok(names)
}

fn label(names: &HashMap<Uuid, String>, id: Option<Uuid>) -> String {
    match id {
        None => "(none)".to_string(),
        Some(id) => names.get(&id).cloned().unwrap_or_else(|| id.to_string()),
    }
}

/// For each time entry in the organization: its location and the event of its shift.
async fn load_entry_links(
    pool: &SqlitePool,
    org: Uuid,
) -> Result<HashMap<Uuid, (Option<Uuid>, Option<Uuid>)>> {
    let rows = sqlx::query_as::<_, (Uuid, Option<Uuid>, Option<Uuid>)>(
        "SELECT te.id, te.location_id, s.event_id
         FROM time_entries te
         LEFT JOIN shifts s ON s.id = te.shift_id AND s.organization_id = te.organization_id
         WHERE te.organization_id = ?",
    )
    .bind(org)
    .fetch_all(pool)
    .await
    .map_err(db_err)?;
    Ok(rows
        .into_iter()
        .map(|(id, loc, ev)| (id, (loc, ev)))
        .collect())
}

/// The location and event of the first source id that is a time entry. Pay lines from other sources
/// (contractor payments, retro lines) have neither.
fn first_entry_links(
    sources: &[Uuid],
    links: &HashMap<Uuid, (Option<Uuid>, Option<Uuid>)>,
) -> (Option<Uuid>, Option<Uuid>) {
    sources
        .iter()
        .find_map(|s| links.get(s))
        .copied()
        .unwrap_or((None, None))
}

#[derive(sqlx::FromRow)]
struct LineRow {
    worker_id: Uuid,
    role_id: Option<Uuid>,
    amount_cents: i64,
    source_ids: String,
    pay_period_id: Uuid,
}

/// Pay run lines from locked or exported runs whose pay period overlaps `[from, to]`.
async fn load_lines(
    pool: &SqlitePool,
    org: Uuid,
    from: NaiveDate,
    to: NaiveDate,
) -> Result<Vec<LineRow>> {
    sqlx::query_as::<_, LineRow>(
        "SELECT l.worker_id, l.role_id, l.amount_cents, l.source_ids, pr.pay_period_id
         FROM pay_run_lines l
         JOIN pay_runs pr ON pr.id = l.pay_run_id AND pr.organization_id = l.organization_id
         JOIN pay_periods pp ON pp.id = pr.pay_period_id
         WHERE l.organization_id = ? AND pr.status IN ('locked', 'exported')
           AND pp.end_date >= ? AND pp.start_date <= ?",
    )
    .bind(org)
    .bind(from)
    .bind(to)
    .fetch_all(pool)
    .await
    .map_err(db_err)
}

fn parse_ids(json: &str) -> Result<Vec<Uuid>> {
    serde_json::from_str(json).map_err(Error::internal)
}

// ---------- RPT-1: hours ----------

/// Hours and gross by worker, role, location, event or pay period. Hours come from approved time entries
/// (entries inside an approved or locked timesheet's pay period, not voided, clocked out) whose work date is
/// in range. Gross comes from pay run lines of locked or exported runs whose pay period overlaps the range.
/// A pay line lands in the group of the first time entry among its sources; lines without one fall under
/// `(none)` for location and event.
pub async fn hours(store: &Store, actor: &Actor, q: &ReportQuery) -> Result<Table> {
    actor.require(Permission::ReportsRead)?;
    let (from, to) = check_range(q.from, q.to)?;
    let group = GroupBy::parse(q.group_by.as_deref())?;
    let org = actor.organization_id;
    let pool = &store.pool;
    let names = load_names(pool, org).await?;
    let links = load_entry_links(pool, org).await?;

    let approved = sqlx::query_as::<_, ApprovedRow>(
        "SELECT te.id, te.organization_id, te.worker_id, te.role_id, te.location_id, te.shift_id,
                te.clock_in, te.clock_out, te.breaks, te.source, te.notes, te.work_date, te.locked,
                te.voided, te.created_by, te.created_at, te.updated_at,
                ts.pay_period_id AS period_id, s.event_id AS event_id
         FROM time_entries te
         JOIN timesheets ts ON ts.worker_id = te.worker_id AND ts.organization_id = te.organization_id
              AND ts.status IN ('approved', 'locked')
         JOIN pay_periods pp ON pp.id = ts.pay_period_id AND pp.organization_id = te.organization_id
         LEFT JOIN shifts s ON s.id = te.shift_id AND s.organization_id = te.organization_id
         WHERE te.organization_id = ? AND te.voided = 0 AND te.clock_out IS NOT NULL
           AND te.work_date BETWEEN ? AND ?
           AND te.work_date BETWEEN pp.start_date AND pp.end_date",
    )
    .bind(org)
    .bind(from)
    .bind(to)
    .fetch_all(pool)
    .await
    .map_err(db_err)?;

    // group key → (minutes, gross cents)
    let mut agg: HashMap<Option<Uuid>, (i64, i64)> = HashMap::new();
    for r in approved {
        let period_id = r.period_id;
        let event_id = r.event_id;
        let entry = r.entry.into_entry()?;
        let Some(m) = worked_minutes(&entry) else {
            continue;
        };
        let dims = Dims {
            worker: entry.worker_id,
            role: Some(entry.role_id),
            location: entry.location_id,
            event: event_id,
            period: Some(period_id),
        };
        agg.entry(pick(&dims, group)).or_default().0 += m.0;
    }
    for l in load_lines(pool, org, from, to).await? {
        let (location, event) = first_entry_links(&parse_ids(&l.source_ids)?, &links);
        let dims = Dims {
            worker: l.worker_id,
            role: l.role_id,
            location,
            event,
            period: Some(l.pay_period_id),
        };
        agg.entry(pick(&dims, group)).or_default().1 += l.amount_cents;
    }

    let mut rows: Vec<(String, i64, i64)> = agg
        .into_iter()
        .map(|(k, (m, c))| (label(&names, k), m, c))
        .collect();
    rows.sort();
    let mut t = Table::new(&[group.as_str(), "minutes", "hours", "gross_cents"]);
    for (name, minutes, cents) in rows {
        t.push(vec![
            json!(name),
            json!(minutes),
            json!(hours_value(minutes)),
            json!(cents),
        ]);
    }
    Ok(t)
}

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

impl EntryRow {
    fn into_entry(self) -> Result<TimeEntry> {
        Ok(TimeEntry {
            id: self.id,
            organization_id: self.organization_id,
            worker_id: self.worker_id,
            role_id: self.role_id,
            location_id: self.location_id,
            shift_id: self.shift_id,
            clock_in: self.clock_in,
            clock_out: self.clock_out,
            breaks: serde_json::from_str::<Vec<Break>>(&self.breaks).map_err(Error::internal)?,
            source: serde_json::from_value::<EntrySource>(Value::String(self.source))
                .map_err(Error::internal)?,
            notes: self.notes,
            work_date: self.work_date,
            locked: self.locked,
            voided: self.voided,
            created_by: self.created_by,
            created_at: self.created_at,
            updated_at: self.updated_at,
        })
    }
}

#[derive(sqlx::FromRow)]
struct ApprovedRow {
    #[sqlx(flatten)]
    entry: EntryRow,
    period_id: Uuid,
    event_id: Option<Uuid>,
}

/// The ids one report row can be grouped by.
#[derive(Clone, Copy)]
struct Dims {
    worker: Uuid,
    role: Option<Uuid>,
    location: Option<Uuid>,
    event: Option<Uuid>,
    period: Option<Uuid>,
}

fn pick(d: &Dims, g: GroupBy) -> Option<Uuid> {
    match g {
        GroupBy::Worker => Some(d.worker),
        GroupBy::Role => d.role,
        GroupBy::Location => d.location,
        GroupBy::Event => d.event,
        GroupBy::Period => d.period,
    }
}

// ---------- RPT-2: labor cost ----------

#[derive(sqlx::FromRow)]
struct ShiftRow {
    event_id: Option<Uuid>,
    starts_at: DateTime<Utc>,
    ends_at: DateTime<Utc>,
    unpaid_break_minutes: i64,
    headcount: i64,
    pay_override: Option<String>,
    default_pay_basis: String,
    default_rate_cents: Option<i64>,
}

/// The hourly rate of a shift in cents: the shift's pay override when it is an hourly line, else the role's
/// default when the role pays hourly, else 0 (non-hourly pay is not priced here).
fn hourly_rate(pay_override: Option<&str>, default_basis: &str, default_rate: Option<i64>) -> i64 {
    match pay_override.and_then(|s| serde_json::from_str::<PayLineInput>(s).ok()) {
        Some(p) if p.basis == PayBasis::Hourly => p.amount.0,
        Some(_) => 0,
        None if default_basis == "hourly" => default_rate.unwrap_or(0),
        None => 0,
    }
}

/// Per event that overlaps the range: scheduled cost (each shift's paid minutes × headcount × hourly rate)
/// against actual cost (pay run lines whose sources include a time entry on one of the event's shifts).
pub async fn labor_cost(store: &Store, actor: &Actor, q: &ReportQuery) -> Result<Table> {
    actor.require(Permission::ReportsRead)?;
    let (from, to) = check_range(q.from, q.to)?;
    let org = actor.organization_id;
    let pool = &store.pool;

    let events = sqlx::query_as::<_, (Uuid, String, NaiveDate, NaiveDate)>(
        "SELECT id, name, starts_on, ends_on FROM events
         WHERE organization_id = ? AND status <> 'cancelled' AND starts_on <= ? AND ends_on >= ?
         ORDER BY starts_on, name, id",
    )
    .bind(org)
    .bind(to)
    .bind(from)
    .fetch_all(pool)
    .await
    .map_err(db_err)?;
    let event_ids: HashSet<Uuid> = events.iter().map(|e| e.0).collect();

    let shifts = sqlx::query_as::<_, ShiftRow>(
        "SELECT s.event_id, s.starts_at, s.ends_at, s.unpaid_break_minutes, s.headcount, s.pay_override,
                r.default_pay_basis, r.default_rate_cents
         FROM shifts s
         JOIN job_roles r ON r.id = s.role_id
         WHERE s.organization_id = ? AND s.event_id IS NOT NULL AND s.status <> 'cancelled'",
    )
    .bind(org)
    .fetch_all(pool)
    .await
    .map_err(db_err)?;
    let mut scheduled: HashMap<Uuid, i64> = HashMap::new();
    for s in &shifts {
        let Some(ev) = s.event_id.filter(|e| event_ids.contains(e)) else {
            continue;
        };
        let minutes =
            Minutes((minutes_between(s.starts_at, s.ends_at).0 - s.unpaid_break_minutes).max(0));
        let rate = hourly_rate(
            s.pay_override.as_deref(),
            &s.default_pay_basis,
            s.default_rate_cents,
        );
        *scheduled.entry(ev).or_default() += scheduled_cost(minutes, s.headcount, Cents(rate)).0;
    }

    let links = load_entry_links(pool, org).await?;
    let mut actual: HashMap<Uuid, i64> = HashMap::new();
    for l in load_lines(pool, org, from, to).await? {
        let (_, event) = first_entry_links(&parse_ids(&l.source_ids)?, &links);
        if let Some(ev) = event {
            *actual.entry(ev).or_default() += l.amount_cents;
        }
    }

    let mut t = Table::new(&[
        "event",
        "starts_on",
        "ends_on",
        "scheduled_cents",
        "actual_cents",
        "variance_cents",
    ]);
    for (id, name, starts, ends) in events {
        let sch = scheduled.get(&id).copied().unwrap_or(0);
        let act = actual.get(&id).copied().unwrap_or(0);
        t.push(vec![
            json!(name),
            json!(starts),
            json!(ends),
            json!(sch),
            json!(act),
            json!(act - sch),
        ]);
    }
    Ok(t)
}

// ---------- RPT-3: overtime ----------

#[derive(sqlx::FromRow)]
struct WeeksRow {
    worker_id: Uuid,
    weeks: String,
}

/// Overtime minutes and premium by worker and workweek, from the workweek summaries stored with locked or
/// exported pay runs. Weeks are kept when their start date is in range.
pub async fn overtime(store: &Store, actor: &Actor, q: &ReportQuery) -> Result<Table> {
    actor.require(Permission::ReportsRead)?;
    let (from, to) = check_range(q.from, q.to)?;
    let org = actor.organization_id;
    let pool = &store.pool;
    let names = load_names(pool, org).await?;

    let rows = sqlx::query_as::<_, WeeksRow>(
        "SELECT w.worker_id, w.weeks
         FROM pay_run_workers w
         JOIN pay_runs pr ON pr.id = w.pay_run_id AND pr.organization_id = w.organization_id
         JOIN pay_periods pp ON pp.id = pr.pay_period_id
         WHERE w.organization_id = ? AND pr.status IN ('locked', 'exported')
           AND pp.end_date >= ? AND pp.start_date <= ?",
    )
    .bind(org)
    .bind(from)
    .bind(to)
    .fetch_all(pool)
    .await
    .map_err(db_err)?;

    // (worker, week start) → (overtime minutes, overtime premium cents)
    let mut agg: HashMap<(Uuid, NaiveDate), (i64, i64)> = HashMap::new();
    for r in rows {
        let weeks: Vec<WeekSummary> = serde_json::from_str(&r.weeks).map_err(Error::internal)?;
        for w in weeks {
            if w.week_start < from || w.week_start > to {
                continue;
            }
            let slot = agg.entry((r.worker_id, w.week_start)).or_default();
            slot.0 += w.overtime_minutes.0;
            slot.1 += w.overtime_premium.0;
        }
    }
    let mut rows: Vec<(String, NaiveDate, i64, i64)> = agg
        .into_iter()
        .map(|((worker, week), (m, p))| (label(&names, Some(worker)), week, m, p))
        .collect();
    rows.sort();
    let mut t = Table::new(&[
        "worker",
        "week_start",
        "overtime_minutes",
        "overtime_premium_cents",
    ]);
    for (worker, week, minutes, premium) in rows {
        t.push(vec![
            json!(worker),
            json!(week),
            json!(minutes),
            json!(premium),
        ]);
    }
    Ok(t)
}

// ---------- RPT-4: year-to-date earnings ----------

#[derive(sqlx::FromRow)]
struct YtdRow {
    worker_id: Uuid,
    worker_type: String,
    first_name: String,
    last_name: String,
    gross_cents: i64,
}

/// Gross paid in the year, per worker, from locked or exported pay runs whose pay date is in `[from, to]`.
/// `from` defaults to January 1 of the year of `to`; `to` is required. Employees are W-2, contractors 1099-NEC.
/// Contractor payments recorded outside pay runs are not included.
pub async fn ytd_earnings(store: &Store, actor: &Actor, q: &ReportQuery) -> Result<Table> {
    actor.require(Permission::ReportsRead)?;
    let to = q.to.ok_or_else(|| {
        Error::Validation(vec![FieldError::new("to", "is required (YYYY-MM-DD)")])
    })?;
    let from = match q.from {
        Some(f) => f,
        None => NaiveDate::from_ymd_opt(to.year(), 1, 1)
            .ok_or_else(|| Error::internal("invalid year"))?,
    };
    let (from, to) = check_range(Some(from), Some(to))?;
    let org = actor.organization_id;

    let rows = sqlx::query_as::<_, YtdRow>(
        "SELECT l.worker_id, w.worker_type, w.legal_first_name AS first_name,
                w.legal_last_name AS last_name, SUM(l.amount_cents) AS gross_cents
         FROM pay_run_lines l
         JOIN pay_runs pr ON pr.id = l.pay_run_id AND pr.organization_id = l.organization_id
         JOIN pay_periods pp ON pp.id = pr.pay_period_id
         JOIN workers w ON w.id = l.worker_id AND w.organization_id = l.organization_id
         WHERE l.organization_id = ? AND pr.status IN ('locked', 'exported')
           AND pp.pay_date BETWEEN ? AND ?
         GROUP BY l.worker_id, w.worker_type, w.legal_first_name, w.legal_last_name",
    )
    .bind(org)
    .bind(from)
    .bind(to)
    .fetch_all(&store.pool)
    .await
    .map_err(db_err)?;

    let mut out: Vec<(&'static str, String, Uuid, i64)> = rows
        .into_iter()
        .map(|r| {
            (
                tax_form(&r.worker_type),
                format!("{} {}", r.first_name, r.last_name),
                r.worker_id,
                r.gross_cents,
            )
        })
        .collect();
    out.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
    let mut t = Table::new(&["tax_form", "worker_id", "worker", "gross_cents"]);
    for (form, name, id, gross) in out {
        t.push(vec![json!(form), json!(id), json!(name), json!(gross)]);
    }
    Ok(t)
}

// ---------- RPT-5: onboarding ----------

/// Open onboarding checklists, overdue open tasks, open upload tasks (documents not yet received), and
/// documents expiring within 30 days of the as-of date (`to`, default today). Confidential documents are
/// left out: only their absence is shown through the upload tasks.
pub async fn onboarding(store: &Store, actor: &Actor, q: &ReportQuery) -> Result<Table> {
    actor.require(Permission::ReportsRead)?;
    let asof = q.to.unwrap_or_else(|| Utc::now().date_naive());
    let org = actor.organization_id;
    let pool = &store.pool;
    let names = load_names(pool, org).await?;
    let mut t = Table::new(&["kind", "worker", "item", "date", "detail"]);

    let checklists = sqlx::query_as::<_, (Uuid, NaiveDate)>(
        "SELECT worker_id, start_date FROM onboarding_checklists
         WHERE organization_id = ? AND status = 'open' ORDER BY start_date, id",
    )
    .bind(org)
    .fetch_all(pool)
    .await
    .map_err(db_err)?;
    for (worker, start) in checklists {
        t.push(vec![
            json!("open_checklist"),
            json!(label(&names, Some(worker))),
            json!("onboarding checklist"),
            json!(start),
            json!("open"),
        ]);
    }

    let overdue = sqlx::query_as::<_, (Uuid, String, NaiveDate)>(
        "SELECT worker_id, title, due_date FROM onboarding_tasks
         WHERE organization_id = ? AND status = 'open' AND kind <> 'upload'
           AND due_date IS NOT NULL AND due_date < ?
         ORDER BY due_date, id",
    )
    .bind(org)
    .bind(asof)
    .fetch_all(pool)
    .await
    .map_err(db_err)?;
    for (worker, title, due) in overdue {
        t.push(vec![
            json!("overdue_task"),
            json!(label(&names, Some(worker))),
            json!(title),
            json!(due),
            json!("overdue"),
        ]);
    }

    let missing = sqlx::query_as::<_, (Uuid, String, Option<NaiveDate>)>(
        "SELECT worker_id, title, due_date FROM onboarding_tasks
         WHERE organization_id = ? AND status = 'open' AND kind = 'upload'
         ORDER BY due_date, id",
    )
    .bind(org)
    .fetch_all(pool)
    .await
    .map_err(db_err)?;
    for (worker, title, due) in missing {
        t.push(vec![
            json!("missing_document"),
            json!(label(&names, Some(worker))),
            json!(title),
            json!(due),
            json!("upload not received"),
        ]);
    }

    let horizon = asof.checked_add_days(chrono::Days::new(30)).unwrap_or(asof);
    let expiring = sqlx::query_as::<_, (Uuid, String, NaiveDate)>(
        "SELECT worker_id, title, expires_on FROM documents
         WHERE organization_id = ? AND archived_at IS NULL AND confidential = 0
           AND worker_id IS NOT NULL AND expires_on IS NOT NULL AND expires_on <= ?
         ORDER BY expires_on, id",
    )
    .bind(org)
    .bind(horizon)
    .fetch_all(pool)
    .await
    .map_err(db_err)?;
    for (worker, title, expires) in expiring {
        let detail = if expires < asof {
            "expired"
        } else {
            "expires within 30 days"
        };
        t.push(vec![
            json!("expiring_document"),
            json!(label(&names, Some(worker))),
            json!(title),
            json!(expires),
            json!(detail),
        ]);
    }
    Ok(t)
}

// ---------- RPT-6: headcount and turnover ----------

/// Employees counted on a date: started on or before it and not ended before it.
async fn headcount_on(pool: &SqlitePool, org: Uuid, on: NaiveDate) -> Result<i64> {
    sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*) FROM workers
         WHERE organization_id = ? AND worker_type = 'employee'
           AND start_date IS NOT NULL AND start_date <= ?
           AND (end_date IS NULL OR end_date > ?)",
    )
    .bind(org)
    .bind(on)
    .bind(on)
    .fetch_one(pool)
    .await
    .map_err(db_err)
}

/// Approved or applied personnel actions of the given types for employees, effective in `[from, to]`.
async fn count_actions(
    pool: &SqlitePool,
    org: Uuid,
    action_types: &[&str],
    from: NaiveDate,
    to: NaiveDate,
) -> Result<i64> {
    let kinds = serde_json::to_string(action_types).map_err(Error::internal)?;
    sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*) FROM personnel_actions pa
         JOIN workers w ON w.id = pa.worker_id AND w.organization_id = pa.organization_id
         WHERE pa.organization_id = ? AND pa.action_type IN (SELECT value FROM json_each(?))
           AND pa.status IN ('approved', 'applied') AND w.worker_type = 'employee'
           AND pa.effective_date BETWEEN ? AND ?",
    )
    .bind(org)
    .bind(kinds)
    .bind(from)
    .bind(to)
    .fetch_one(pool)
    .await
    .map_err(db_err)
}

/// One row per month from `from` to `to`: headcount at the start and end of the month, hires and
/// terminations (personnel actions), and turnover = terminations ÷ average of the start and end headcount.
pub async fn headcount(store: &Store, actor: &Actor, q: &ReportQuery) -> Result<Table> {
    actor.require(Permission::ReportsRead)?;
    let (from, to) = check_range(q.from, q.to)?;
    let org = actor.organization_id;
    let pool = &store.pool;
    let mut t = Table::new(&[
        "month",
        "headcount_start",
        "headcount_end",
        "hires",
        "terminations",
        "turnover_pct",
    ]);
    for m in months_in(from, to) {
        let end = month_end(m);
        let prev_end = m.pred_opt().unwrap_or(m);
        let start_count = headcount_on(pool, org, prev_end).await?;
        let end_count = headcount_on(pool, org, end).await?;
        let hires = count_actions(pool, org, &["hire", "rehire"], m, end).await?;
        let terms = count_actions(pool, org, &["termination"], m, end).await?;
        t.push(vec![
            json!(format!("{:04}-{:02}", m.year(), m.month())),
            json!(start_count),
            json!(end_count),
            json!(hires),
            json!(terms),
            json!(turnover_pct(terms, start_count, end_count)),
        ]);
    }
    Ok(t)
}

// ---------- RPT-8: audit export ----------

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

#[derive(sqlx::FromRow)]
struct SheetRow {
    id: Uuid,
    pay_period_id: Uuid,
    period_start: NaiveDate,
    period_end: NaiveDate,
    status: String,
    submitted_at: Option<DateTime<Utc>>,
    approved_by: Option<Uuid>,
    approved_at: Option<DateTime<Utc>>,
    locked_at: Option<DateTime<Utc>>,
    comments: String,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

#[derive(sqlx::FromRow)]
struct WorkerLineRow {
    line_id: Uuid,
    pay_run_id: Uuid,
    pay_period_id: Uuid,
    pay_run_status: String,
    position: i64,
    earning: String,
    role_id: Option<Uuid>,
    minutes: Option<i64>,
    quantity: Option<i64>,
    rate_cents: Option<i64>,
    amount_cents: i64,
    explanation: String,
    source_ids: String,
    for_period_id: Option<Uuid>,
    period_start: NaiveDate,
    period_end: NaiveDate,
    created_at: DateTime<Utc>,
}

#[derive(sqlx::FromRow)]
struct AgreementRow {
    id: Uuid,
    version: i64,
    effective_date: NaiveDate,
    notes: Option<String>,
    source_offer_id: Option<Uuid>,
    created_by: Uuid,
    created_at: DateTime<Utc>,
}

#[derive(sqlx::FromRow)]
struct AgreementLineRow {
    agreement_id: Uuid,
    position: i64,
    role_id: Option<Uuid>,
    basis: String,
    amount_cents: i64,
    unit_label: Option<String>,
    commission_bps: Option<i64>,
    commission_base: Option<String>,
    draw_cents: Option<i64>,
    overtime_eligible: bool,
    description: Option<String>,
}

#[derive(sqlx::FromRow)]
struct ActionRow {
    id: Uuid,
    action_type: String,
    effective_date: NaiveDate,
    reason_code: String,
    notes: Option<String>,
    change: String,
    status: String,
    requested_by: Uuid,
    approved_by: Option<Uuid>,
    decided_at: Option<DateTime<Utc>>,
    applied_at: Option<DateTime<Utc>>,
    decision_note: Option<String>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

#[derive(sqlx::FromRow)]
struct AuditRow {
    id: Uuid,
    actor_user_id: Uuid,
    actor_type: String,
    action: String,
    entity_type: String,
    entity_id: Uuid,
    before_json: Option<String>,
    after_json: Option<String>,
    at: DateTime<Utc>,
}

/// Parses a stored JSON text column. Unparseable text becomes `null` rather than failing the export.
fn raw_json(s: &str) -> Value {
    serde_json::from_str(s).unwrap_or(Value::Null)
}

/// Midnight UTC at the start of a calendar day.
fn day_start(d: NaiveDate) -> Result<DateTime<Utc>> {
    d.and_hms_opt(0, 0, 0)
        .map(|t| t.and_utc())
        .ok_or_else(|| Error::internal("invalid date"))
}

/// The audit export for one worker (RPT-8): time entries with their revisions, timesheets with their
/// approvals, locked or exported pay run lines, compensation agreements, personnel actions, and the audit
/// log rows about the worker or its records, for `[from, to]`. Requires `ReportsRead` and `AuditRead` and a
/// person. The export writes an `audit_export` entry in the same transaction.
pub async fn audit_export(
    store: &Store,
    actor: &Actor,
    worker_id: Uuid,
    q: &ReportQuery,
) -> Result<Value> {
    actor.require(Permission::ReportsRead)?;
    actor.require(Permission::AuditRead)?;
    if !actor.is_human() {
        return Err(Error::Forbidden(
            "the audit export is for a person, not an agent".into(),
        ));
    }
    let (from, to) = check_range(q.from, q.to)?;
    let org = actor.organization_id;
    let mut tx = store.begin().await?;

    let worker_name: Option<String> = sqlx::query_scalar(
        "SELECT legal_first_name || ' ' || legal_last_name FROM workers
         WHERE id = ? AND organization_id = ?",
    )
    .bind(worker_id)
    .bind(org)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_err)?;
    let worker_name = worker_name.ok_or(Error::NotFound("worker"))?;

    // Time entries and their revisions.
    let entries = sqlx::query_as::<_, EntryRow>(
        "SELECT id, organization_id, worker_id, role_id, location_id, shift_id, clock_in, clock_out, breaks,
                source, notes, work_date, locked, voided, created_by, created_at, updated_at
         FROM time_entries
         WHERE organization_id = ? AND worker_id = ? AND work_date BETWEEN ? AND ?
         ORDER BY clock_in, id",
    )
    .bind(org)
    .bind(worker_id)
    .bind(from)
    .bind(to)
    .fetch_all(&mut *tx)
    .await
    .map_err(db_err)?;
    let revisions = sqlx::query_as::<_, RevisionRow>(
        "SELECT r.id, r.entry_id, r.changed_by, r.reason, r.before_json, r.after_json, r.at
         FROM time_entry_revisions r
         JOIN time_entries te ON te.id = r.entry_id AND te.organization_id = r.organization_id
         WHERE r.organization_id = ? AND te.worker_id = ? AND te.work_date BETWEEN ? AND ?
         ORDER BY r.at, r.id",
    )
    .bind(org)
    .bind(worker_id)
    .bind(from)
    .bind(to)
    .fetch_all(&mut *tx)
    .await
    .map_err(db_err)?;
    let mut revs_by_entry: HashMap<Uuid, Vec<Value>> = HashMap::new();
    for r in revisions {
        revs_by_entry.entry(r.entry_id).or_default().push(json!({
            "id": r.id,
            "changed_by": r.changed_by,
            "reason": r.reason,
            "before": raw_json(&r.before_json),
            "after": raw_json(&r.after_json),
            "at": r.at,
        }));
    }
    let mut time_entries = Vec::new();
    let mut entry_ids: Vec<Uuid> = Vec::new();
    for e in entries {
        let entry = e.into_entry()?;
        let mut obj = serde_json::to_value(&entry).map_err(Error::internal)?;
        obj["revisions"] = Value::Array(revs_by_entry.remove(&entry.id).unwrap_or_default());
        entry_ids.push(entry.id);
        time_entries.push(obj);
    }

    // Timesheets with their approval state.
    let sheets = sqlx::query_as::<_, SheetRow>(
        "SELECT ts.id, ts.pay_period_id, pp.start_date AS period_start, pp.end_date AS period_end, ts.status,
                ts.submitted_at, ts.approved_by, ts.approved_at, ts.locked_at, ts.comments,
                ts.created_at, ts.updated_at
         FROM timesheets ts
         JOIN pay_periods pp ON pp.id = ts.pay_period_id
         WHERE ts.organization_id = ? AND ts.worker_id = ? AND pp.end_date >= ? AND pp.start_date <= ?
         ORDER BY pp.start_date, ts.id",
    )
    .bind(org)
    .bind(worker_id)
    .bind(from)
    .bind(to)
    .fetch_all(&mut *tx)
    .await
    .map_err(db_err)?;
    let sheet_ids: Vec<Uuid> = sheets.iter().map(|s| s.id).collect();
    let timesheets: Vec<Value> = sheets
        .into_iter()
        .map(|s| {
            json!({
                "id": s.id,
                "pay_period_id": s.pay_period_id,
                "period_start": s.period_start,
                "period_end": s.period_end,
                "status": s.status,
                "submitted_at": s.submitted_at,
                "approved_by": s.approved_by,
                "approved_at": s.approved_at,
                "locked_at": s.locked_at,
                "comments": raw_json(&s.comments),
                "created_at": s.created_at,
                "updated_at": s.updated_at,
            })
        })
        .collect();

    // Pay run lines from locked or exported runs.
    let lines = sqlx::query_as::<_, WorkerLineRow>(
        "SELECT l.id AS line_id, l.pay_run_id, pr.pay_period_id, pr.status AS pay_run_status, l.position,
                l.earning, l.role_id, l.minutes, l.quantity, l.rate_cents, l.amount_cents, l.explanation,
                l.source_ids, l.for_period_id, pp.start_date AS period_start, pp.end_date AS period_end,
                l.created_at
         FROM pay_run_lines l
         JOIN pay_runs pr ON pr.id = l.pay_run_id AND pr.organization_id = l.organization_id
         JOIN pay_periods pp ON pp.id = pr.pay_period_id
         WHERE l.organization_id = ? AND l.worker_id = ? AND pr.status IN ('locked', 'exported')
           AND pp.end_date >= ? AND pp.start_date <= ?
         ORDER BY pp.start_date, l.position",
    )
    .bind(org)
    .bind(worker_id)
    .bind(from)
    .bind(to)
    .fetch_all(&mut *tx)
    .await
    .map_err(db_err)?;
    let mut run_ids: Vec<Uuid> = Vec::new();
    let pay_run_lines: Vec<Value> = lines
        .into_iter()
        .map(|l| {
            run_ids.push(l.pay_run_id);
            json!({
                "id": l.line_id,
                "pay_run_id": l.pay_run_id,
                "pay_period_id": l.pay_period_id,
                "period_start": l.period_start,
                "period_end": l.period_end,
                "pay_run_status": l.pay_run_status,
                "position": l.position,
                "earning": l.earning,
                "role_id": l.role_id,
                "minutes": l.minutes,
                "quantity": l.quantity,
                "rate_cents": l.rate_cents,
                "amount_cents": l.amount_cents,
                "explanation": l.explanation,
                "source_ids": raw_json(&l.source_ids),
                "for_period_id": l.for_period_id,
                "created_at": l.created_at,
            })
        })
        .collect();

    // Compensation agreements in effect by the end of the range, with their pay lines.
    let agreements = sqlx::query_as::<_, AgreementRow>(
        "SELECT id, version, effective_date, notes, source_offer_id, created_by, created_at
         FROM compensation_agreements
         WHERE organization_id = ? AND worker_id = ? AND effective_date <= ?
         ORDER BY version",
    )
    .bind(org)
    .bind(worker_id)
    .bind(to)
    .fetch_all(&mut *tx)
    .await
    .map_err(db_err)?;
    let agreement_lines = sqlx::query_as::<_, AgreementLineRow>(
        "SELECT pl.agreement_id, pl.position, pl.role_id, pl.basis, pl.amount_cents, pl.unit_label,
                pl.commission_bps, pl.commission_base, pl.draw_cents, pl.overtime_eligible, pl.description
         FROM pay_lines pl
         JOIN compensation_agreements ca ON ca.id = pl.agreement_id AND ca.organization_id = pl.organization_id
         WHERE ca.organization_id = ? AND ca.worker_id = ? AND ca.effective_date <= ?
         ORDER BY pl.agreement_id, pl.position",
    )
    .bind(org)
    .bind(worker_id)
    .bind(to)
    .fetch_all(&mut *tx)
    .await
    .map_err(db_err)?;
    let mut lines_by_agreement: HashMap<Uuid, Vec<Value>> = HashMap::new();
    for l in agreement_lines {
        lines_by_agreement
            .entry(l.agreement_id)
            .or_default()
            .push(json!({
                "position": l.position,
                "role_id": l.role_id,
                "basis": l.basis,
                "amount_cents": l.amount_cents,
                "unit_label": l.unit_label,
                "commission_bps": l.commission_bps,
                "commission_base": l.commission_base,
                "draw_cents": l.draw_cents,
                "overtime_eligible": l.overtime_eligible,
                "description": l.description,
            }));
    }
    let mut agreement_ids: Vec<Uuid> = Vec::new();
    let agreement_out: Vec<Value> = agreements
        .into_iter()
        .map(|a| {
            agreement_ids.push(a.id);
            json!({
                "id": a.id,
                "version": a.version,
                "effective_date": a.effective_date,
                "notes": a.notes,
                "source_offer_id": a.source_offer_id,
                "created_by": a.created_by,
                "created_at": a.created_at,
                "pay_lines": lines_by_agreement.remove(&a.id).unwrap_or_default(),
            })
        })
        .collect();

    // Personnel actions effective in range.
    let actions = sqlx::query_as::<_, ActionRow>(
        "SELECT id, action_type, effective_date, reason_code, notes, change, status, requested_by,
                approved_by, decided_at, applied_at, decision_note, created_at, updated_at
         FROM personnel_actions
         WHERE organization_id = ? AND worker_id = ? AND effective_date BETWEEN ? AND ?
         ORDER BY effective_date, id",
    )
    .bind(org)
    .bind(worker_id)
    .bind(from)
    .bind(to)
    .fetch_all(&mut *tx)
    .await
    .map_err(db_err)?;
    let mut action_ids: Vec<Uuid> = Vec::new();
    let action_out: Vec<Value> = actions
        .into_iter()
        .map(|a| {
            action_ids.push(a.id);
            json!({
                "id": a.id,
                "action_type": a.action_type,
                "effective_date": a.effective_date,
                "reason_code": a.reason_code,
                "notes": a.notes,
                "change": raw_json(&a.change),
                "status": a.status,
                "requested_by": a.requested_by,
                "approved_by": a.approved_by,
                "decided_at": a.decided_at,
                "applied_at": a.applied_at,
                "decision_note": a.decision_note,
                "created_at": a.created_at,
                "updated_at": a.updated_at,
            })
        })
        .collect();

    // Audit rows about the worker or any record above, in range.
    let mut subjects: HashSet<Uuid> = HashSet::new();
    subjects.insert(worker_id);
    subjects.extend(entry_ids);
    subjects.extend(sheet_ids);
    subjects.extend(run_ids);
    subjects.extend(agreement_ids);
    subjects.extend(action_ids);
    let start = day_start(from)?;
    let end = day_start(to.succ_opt().unwrap_or(to))?;
    let audit_rows = sqlx::query_as::<_, AuditRow>(
        "SELECT id, actor_user_id, actor_type, action, entity_type, entity_id, before_json, after_json, at
         FROM audit_log
         WHERE organization_id = ? AND at >= ? AND at < ?
         ORDER BY at, id",
    )
    .bind(org)
    .bind(start)
    .bind(end)
    .fetch_all(&mut *tx)
    .await
    .map_err(db_err)?;
    let audit_out: Vec<Value> = audit_rows
        .into_iter()
        .filter(|r| subjects.contains(&r.entity_id))
        .map(|r| {
            json!({
                "id": r.id,
                "actor_user_id": r.actor_user_id,
                "actor_type": r.actor_type,
                "action": r.action,
                "entity_type": r.entity_type,
                "entity_id": r.entity_id,
                "before": r.before_json.as_deref().map(raw_json),
                "after": r.after_json.as_deref().map(raw_json),
                "at": r.at,
            })
        })
        .collect();

    let counts = json!({
        "time_entries": time_entries.len(),
        "timesheets": timesheets.len(),
        "pay_run_lines": pay_run_lines.len(),
        "agreements": agreement_out.len(),
        "personnel_actions": action_out.len(),
        "audit_log": audit_out.len(),
    });
    audit::record(
        &mut tx,
        actor,
        "audit_export",
        "worker",
        worker_id,
        None::<&()>,
        Some(&json!({ "from": from, "to": to, "sections": counts })),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;

    Ok(json!({
        "worker_id": worker_id,
        "worker": worker_name,
        "from": from,
        "to": to,
        "sections": {
            "time_entries": time_entries,
            "timesheets": timesheets,
            "pay_run_lines": pay_run_lines,
            "agreements": agreement_out,
            "personnel_actions": action_out,
            "audit_log": audit_out,
        },
    }))
}

#[cfg(test)]
mod tests {
    //! Fixtures are inserted with SQL so each test states exactly the rows it reads.
    use super::*;
    use chrono::TimeZone;
    use hrms_core::auth::ActorType;
    use hrms_core::ids::new_id;

    use crate::db::now;
    use crate::testing::{actor_with, bootstrap, setup};
    use crate::users::authenticate;

    fn d(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    fn ts(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    fn q(from: &str, to: &str) -> ReportQuery {
        ReportQuery {
            from: Some(d(from)),
            to: Some(d(to)),
            group_by: None,
        }
    }

    /// Ids of the rows the base fixture creates and the tests read back.
    struct Fx {
        employer: Uuid,
        worker: Uuid,
        run: Uuid,
        shift: Uuid,
        entry: Uuid,
    }

    /// One employer, a location, a $20/h role, one employee, a closed January pay period with an approved
    /// timesheet, one 8-hour clocked entry on a shift of event "Expo", and a locked pay run with two lines.
    async fn seed(store: &Store, owner: &Actor) -> Fx {
        let org = owner.organization_id;
        let uid = owner.user_id;
        let t = now();
        let mut conn = store.pool.acquire().await.unwrap();
        let (employer, location, role, worker) = (new_id(), new_id(), new_id(), new_id());
        let (period, run, event, shift, entry, schedule) =
            (new_id(), new_id(), new_id(), new_id(), new_id(), new_id());
        sqlx::query("INSERT INTO legal_employers (id, organization_id, name, address_line1, address_city, address_state, address_postal_code, active, created_at, updated_at) VALUES (?, ?, 'Acme LLC', '1 Main', 'Austin', 'TX', '78701', 1, ?, ?)")
            .bind(employer).bind(org).bind(t).bind(t).execute(&mut *conn).await.unwrap();
        sqlx::query("INSERT INTO work_locations (id, organization_id, legal_employer_id, name, address_line1, address_city, address_state, address_postal_code, time_zone, active, created_at, updated_at) VALUES (?, ?, ?, 'Downtown', '1 Main', 'Austin', 'TX', '78701', 'America/Chicago', 1, ?, ?)")
            .bind(location).bind(org).bind(employer).bind(t).bind(t).execute(&mut *conn).await.unwrap();
        sqlx::query("INSERT INTO job_roles (id, organization_id, name, default_pay_basis, default_rate_cents, eligibility, flsa_exempt_eligible, active, created_at, updated_at) VALUES (?, ?, 'Server', 'hourly', 2000, 'both', 0, 1, ?, ?)")
            .bind(role).bind(org).bind(t).bind(t).execute(&mut *conn).await.unwrap();
        sqlx::query("INSERT INTO workers (id, organization_id, legal_first_name, legal_last_name, worker_type, status, legal_employer_id, start_date, created_at, updated_at) VALUES (?, ?, 'Ann', 'Lee', 'employee', 'active', ?, '2025-06-01', ?, ?)")
            .bind(worker).bind(org).bind(employer).bind(t).bind(t).execute(&mut *conn).await.unwrap();
        sqlx::query("INSERT INTO pay_schedules (id, organization_id, legal_employer_id, name, frequency, anchor_start, pay_day_offset_days, active, created_at, updated_at) VALUES (?, ?, ?, 'Biweekly', 'biweekly', '2026-01-01', 5, 1, ?, ?)")
            .bind(schedule).bind(org).bind(employer).bind(t).bind(t).execute(&mut *conn).await.unwrap();
        sqlx::query("INSERT INTO pay_periods (id, organization_id, schedule_id, start_date, end_date, pay_date, status, created_at) VALUES (?, ?, ?, '2026-01-01', '2026-01-14', '2026-01-19', 'closed', ?)")
            .bind(period).bind(org).bind(schedule).bind(t).execute(&mut *conn).await.unwrap();
        sqlx::query("INSERT INTO events (id, organization_id, name, location_id, starts_on, ends_on, custom_fields, status, created_at, updated_at) VALUES (?, ?, 'Expo', ?, '2026-01-05', '2026-01-05', '{}', 'confirmed', ?, ?)")
            .bind(event).bind(org).bind(location).bind(t).bind(t).execute(&mut *conn).await.unwrap();
        sqlx::query("INSERT INTO shifts (id, organization_id, event_id, location_id, role_id, starts_at, ends_at, unpaid_break_minutes, headcount, fill_method, status, created_at, updated_at) VALUES (?, ?, ?, ?, ?, '2026-01-05T09:00:00Z', '2026-01-05T17:00:00Z', 30, 1, 'assign', 'published', ?, ?)")
            .bind(shift).bind(org).bind(event).bind(location).bind(role).bind(t).bind(t).execute(&mut *conn).await.unwrap();
        // 8 hours clocked, 30 minutes unpaid break: 450 worked minutes.
        sqlx::query("INSERT INTO time_entries (id, organization_id, worker_id, role_id, location_id, shift_id, clock_in, clock_out, breaks, source, work_date, locked, voided, created_by, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, '2026-01-05T09:00:00Z', '2026-01-05T17:00:00Z', '[{\"start\":\"2026-01-05T12:00:00Z\",\"end\":\"2026-01-05T12:30:00Z\",\"paid\":false}]', 'clock', '2026-01-05', 1, 0, ?, ?, ?)")
            .bind(entry).bind(org).bind(worker).bind(role).bind(location).bind(shift).bind(uid).bind(t).bind(t).execute(&mut *conn).await.unwrap();
        sqlx::query("INSERT INTO timesheets (id, organization_id, worker_id, pay_period_id, status, approved_by, approved_at, comments, created_at, updated_at) VALUES (?, ?, ?, ?, 'approved', ?, ?, '[]', ?, ?)")
            .bind(new_id()).bind(org).bind(worker).bind(period).bind(uid).bind(t).bind(t).bind(t).execute(&mut *conn).await.unwrap();
        sqlx::query("INSERT INTO pay_runs (id, organization_id, pay_period_id, legal_employer_id, status, gross_cents, worker_count, created_by, locked_by, locked_at, created_at, updated_at) VALUES (?, ?, ?, ?, 'locked', 0, 1, ?, ?, ?, ?, ?)")
            .bind(run).bind(org).bind(period).bind(employer).bind(uid).bind(uid).bind(t).bind(t).bind(t).execute(&mut *conn).await.unwrap();
        // Regular pay for the entry: $150.00. Plus a $25.00 bonus from no time entry.
        let regular = json!([entry]).to_string();
        insert_line(
            &mut conn,
            org,
            run,
            worker,
            1,
            "regular",
            Some(role),
            15000,
            &regular,
            t,
        )
        .await;
        insert_line(&mut conn, org, run, worker, 2, "bonus", None, 2500, "[]", t).await;
        let weeks = json!([{
            "week_start": "2026-01-04",
            "total_minutes": 2400,
            "regular_minutes": 2400,
            "overtime_minutes": 0,
            "straight_time": 0,
            "regular_rate_per_hour": 0,
            "overtime_premium": 0,
            "explanation": []
        }])
        .to_string();
        sqlx::query("INSERT INTO pay_run_workers (id, organization_id, pay_run_id, worker_id, worker_type, gross_cents, worked_minutes, warnings, weeks, created_at) VALUES (?, ?, ?, ?, 'employee', 17500, 450, '[]', ?, ?)")
            .bind(new_id()).bind(org).bind(run).bind(worker).bind(weeks).bind(t).execute(&mut *conn).await.unwrap();
        Fx {
            employer,
            worker,
            run,
            shift,
            entry,
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn insert_line(
        conn: &mut sqlx::SqliteConnection,
        org: Uuid,
        run: Uuid,
        worker: Uuid,
        position: i64,
        earning: &str,
        role: Option<Uuid>,
        amount: i64,
        sources: &str,
        t: DateTime<Utc>,
    ) {
        sqlx::query("INSERT INTO pay_run_lines (id, organization_id, pay_run_id, worker_id, position, earning, role_id, amount_cents, explanation, source_ids, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, 'test', ?, ?)")
            .bind(new_id()).bind(org).bind(run).bind(worker).bind(position).bind(earning).bind(role).bind(amount).bind(sources).bind(t)
            .execute(&mut *conn).await.unwrap();
    }

    fn cell(t: &Table, row: usize, col: &str) -> Value {
        let i = t.columns.iter().position(|c| c == col).unwrap();
        t.rows[row][i].clone()
    }

    #[tokio::test]
    async fn hours_by_worker_combines_entries_and_pay() {
        let (store, owner) = setup().await;
        seed(&store, &owner).await;
        let t = hours(&store, &owner, &q("2026-01-01", "2026-01-31"))
            .await
            .unwrap();
        assert_eq!(t.columns, ["worker", "minutes", "hours", "gross_cents"]);
        assert_eq!(t.rows.len(), 1);
        assert_eq!(cell(&t, 0, "worker"), json!("Ann Lee"));
        assert_eq!(cell(&t, 0, "minutes"), json!(450));
        assert_eq!(cell(&t, 0, "hours"), json!(7.5));
        assert_eq!(cell(&t, 0, "gross_cents"), json!(17500));
    }

    #[tokio::test]
    async fn hours_group_by_location_and_event() {
        let (store, owner) = setup().await;
        seed(&store, &owner).await;
        let mut by_loc = q("2026-01-01", "2026-01-31");
        by_loc.group_by = Some("location".into());
        let t = hours(&store, &owner, &by_loc).await.unwrap();
        assert_eq!(t.columns[0], "location");
        // Rows sort by label: "(none)" holds the bonus, which has no time entry; Downtown holds the entry.
        assert_eq!(t.rows.len(), 2);
        assert_eq!(cell(&t, 0, "location"), json!("(none)"));
        assert_eq!(cell(&t, 0, "gross_cents"), json!(2500));
        assert_eq!(cell(&t, 1, "location"), json!("Downtown"));
        assert_eq!(cell(&t, 1, "minutes"), json!(450));
        assert_eq!(cell(&t, 1, "gross_cents"), json!(15000));
        let mut by_event = q("2026-01-01", "2026-01-31");
        by_event.group_by = Some("event".into());
        let t = hours(&store, &owner, &by_event).await.unwrap();
        // The $25.00 bonus has no time entry, so it falls under (none).
        assert_eq!(t.rows.len(), 2);
        assert_eq!(cell(&t, 0, "event"), json!("(none)"));
        assert_eq!(cell(&t, 0, "gross_cents"), json!(2500));
        assert_eq!(cell(&t, 1, "event"), json!("Expo"));
        assert_eq!(cell(&t, 1, "gross_cents"), json!(15000));
    }

    #[tokio::test]
    async fn hours_group_by_period_and_role() {
        let (store, owner) = setup().await;
        seed(&store, &owner).await;
        let mut by_period = q("2026-01-01", "2026-01-31");
        by_period.group_by = Some("period".into());
        let t = hours(&store, &owner, &by_period).await.unwrap();
        assert_eq!(cell(&t, 0, "period"), json!("2026-01-01 to 2026-01-14"));
        let mut by_role = q("2026-01-01", "2026-01-31");
        by_role.group_by = Some("role".into());
        let t = hours(&store, &owner, &by_role).await.unwrap();
        assert_eq!(cell(&t, 0, "role"), json!("(none)"));
        assert_eq!(cell(&t, 0, "gross_cents"), json!(2500));
        assert_eq!(cell(&t, 1, "role"), json!("Server"));
        assert_eq!(cell(&t, 1, "minutes"), json!(450));
    }

    #[tokio::test]
    async fn hours_outside_range_is_empty() {
        let (store, owner) = setup().await;
        seed(&store, &owner).await;
        let t = hours(&store, &owner, &q("2026-03-01", "2026-03-31"))
            .await
            .unwrap();
        assert!(t.rows.is_empty());
    }

    #[tokio::test]
    async fn reports_validate_input() {
        let (store, owner) = setup().await;
        let no_to = ReportQuery {
            from: Some(d("2026-01-01")),
            ..Default::default()
        };
        assert!(matches!(
            hours(&store, &owner, &no_to).await,
            Err(Error::Validation(_))
        ));
        let mut bad_group = q("2026-01-01", "2026-01-31");
        bad_group.group_by = Some("shift".into());
        assert!(matches!(
            hours(&store, &owner, &bad_group).await,
            Err(Error::Validation(_))
        ));
        assert!(matches!(
            run(&store, &owner, "nope", &q("2026-01-01", "2026-01-31")).await,
            Err(Error::NotFound("report"))
        ));
    }

    #[tokio::test]
    async fn reports_need_reports_read() {
        let (store, owner) = setup().await;
        let manager = actor_with(&store, &owner, &[hrms_core::auth::AccessRole::Manager]).await;
        let range = q("2026-01-01", "2026-01-31");
        assert!(matches!(
            hours(&store, &manager, &range).await,
            Err(Error::Forbidden(_))
        ));
        assert!(matches!(
            run(&store, &manager, "headcount", &range).await,
            Err(Error::Forbidden(_))
        ));
        let accountant =
            actor_with(&store, &owner, &[hrms_core::auth::AccessRole::Accountant]).await;
        assert!(hours(&store, &accountant, &range).await.is_ok());
    }

    #[tokio::test]
    async fn other_organization_is_invisible() {
        let (store, owner) = setup().await;
        seed(&store, &owner).await;
        let other = bootstrap(&store).await;
        let other_actor = authenticate(&store, &other.token).await.unwrap();
        seed(&store, &other_actor).await;
        let t = hours(&store, &owner, &q("2026-01-01", "2026-01-31"))
            .await
            .unwrap();
        assert_eq!(cell(&t, 0, "gross_cents"), json!(17500));
        assert_eq!(t.rows.len(), 1);
        let mine = labor_cost(&store, &owner, &q("2026-01-01", "2026-01-31"))
            .await
            .unwrap();
        assert_eq!(mine.rows.len(), 1);
    }

    #[tokio::test]
    async fn labor_cost_compares_schedule_to_actual() {
        let (store, owner) = setup().await;
        seed(&store, &owner).await;
        let t = labor_cost(&store, &owner, &q("2026-01-01", "2026-01-31"))
            .await
            .unwrap();
        assert_eq!(t.rows.len(), 1);
        assert_eq!(cell(&t, 0, "event"), json!("Expo"));
        // 8 h less 30 min break = 450 min at $20/h = $150.00.
        assert_eq!(cell(&t, 0, "scheduled_cents"), json!(15000));
        // The $150.00 regular line is sourced from the shift's entry; the bonus is not.
        assert_eq!(cell(&t, 0, "actual_cents"), json!(15000));
        assert_eq!(cell(&t, 0, "variance_cents"), json!(0));
    }

    #[tokio::test]
    async fn labor_cost_uses_pay_override_rate() {
        let (store, owner) = setup().await;
        let fx = seed(&store, &owner).await;
        let over = json!({"basis": "hourly", "amount": 3000}).to_string();
        sqlx::query("UPDATE shifts SET pay_override = ? WHERE id = ?")
            .bind(over)
            .bind(fx.shift)
            .execute(&store.pool)
            .await
            .unwrap();
        let t = labor_cost(&store, &owner, &q("2026-01-01", "2026-01-31"))
            .await
            .unwrap();
        // 450 min at $30/h = $225.00.
        assert_eq!(cell(&t, 0, "scheduled_cents"), json!(22500));
        assert_eq!(cell(&t, 0, "variance_cents"), json!(-7500));
    }

    #[tokio::test]
    async fn overtime_reports_weeks_in_range() {
        let (store, owner) = setup().await;
        let fx = seed(&store, &owner).await;
        let weeks = json!([
            {"week_start": "2026-01-04", "total_minutes": 3000, "regular_minutes": 2400,
             "overtime_minutes": 600, "straight_time": 0, "regular_rate_per_hour": 0,
             "overtime_premium": 1500, "explanation": []},
            {"week_start": "2025-12-28", "total_minutes": 3000, "regular_minutes": 2400,
             "overtime_minutes": 600, "straight_time": 0, "regular_rate_per_hour": 0,
             "overtime_premium": 999, "explanation": []}
        ])
        .to_string();
        sqlx::query("UPDATE pay_run_workers SET weeks = ? WHERE pay_run_id = ?")
            .bind(weeks)
            .bind(fx.run)
            .execute(&store.pool)
            .await
            .unwrap();
        let t = overtime(&store, &owner, &q("2026-01-01", "2026-01-31"))
            .await
            .unwrap();
        assert_eq!(t.rows.len(), 1);
        assert_eq!(cell(&t, 0, "worker"), json!("Ann Lee"));
        assert_eq!(cell(&t, 0, "week_start"), json!("2026-01-04"));
        assert_eq!(cell(&t, 0, "overtime_minutes"), json!(600));
        assert_eq!(cell(&t, 0, "overtime_premium_cents"), json!(1500));
    }

    #[tokio::test]
    async fn ytd_splits_w2_and_1099_by_pay_date() {
        let (store, owner) = setup().await;
        let fx = seed(&store, &owner).await;
        let t = hours_ytd(&store, &owner).await;
        assert_eq!(t.rows.len(), 1);
        assert_eq!(cell(&t, 0, "tax_form"), json!("W-2"));
        assert_eq!(cell(&t, 0, "gross_cents"), json!(17500));

        // A contractor paid in the same period lands on 1099-NEC.
        let con = new_id();
        let t_now = now();
        sqlx::query("INSERT INTO workers (id, organization_id, legal_first_name, legal_last_name, worker_type, status, legal_employer_id, created_at, updated_at) VALUES (?, ?, 'Cy', 'Dane', 'contractor', 'active', ?, ?, ?)")
            .bind(con).bind(owner.organization_id).bind(fx.employer).bind(t_now).bind(t_now)
            .execute(&store.pool).await.unwrap();
        let mut conn = store.pool.acquire().await.unwrap();
        insert_line(
            &mut conn,
            owner.organization_id,
            fx.run,
            con,
            3,
            "per_event",
            None,
            4000,
            "[]",
            t_now,
        )
        .await;
        drop(conn);
        let t = hours_ytd(&store, &owner).await;
        assert_eq!(t.rows.len(), 2);
        assert_eq!(cell(&t, 0, "tax_form"), json!("1099-NEC"));
        assert_eq!(cell(&t, 0, "gross_cents"), json!(4000));
        assert_eq!(cell(&t, 1, "tax_form"), json!("W-2"));
    }

    async fn hours_ytd(store: &Store, owner: &Actor) -> Table {
        let query = ReportQuery {
            to: Some(d("2026-12-31")),
            ..Default::default()
        };
        ytd_earnings(store, owner, &query).await.unwrap()
    }

    #[tokio::test]
    async fn onboarding_lists_open_work_and_expiring_documents() {
        let (store, owner) = setup().await;
        let fx = seed(&store, &owner).await;
        let t_now = now();
        let checklist = new_id();
        sqlx::query("INSERT INTO onboarding_checklists (id, organization_id, worker_id, status, start_date, state, created_by, created_at) VALUES (?, ?, ?, 'open', '2026-01-02', '{}', ?, ?)")
            .bind(checklist).bind(owner.organization_id).bind(fx.worker).bind(owner.user_id).bind(t_now)
            .execute(&store.pool).await.unwrap();
        for (title, kind, due) in [
            ("Sign handbook", "acknowledgement", "2026-01-03"),
            ("Upload license", "upload", "2026-02-01"),
        ] {
            sqlx::query("INSERT INTO onboarding_tasks (id, organization_id, checklist_id, worker_id, position, key, title, kind, assignee, required, due_date, status, created_at, updated_at) VALUES (?, ?, ?, ?, 1, ?, ?, ?, 'worker', 1, ?, 'open', ?, ?)")
                .bind(new_id()).bind(owner.organization_id).bind(checklist).bind(fx.worker).bind(title).bind(title).bind(kind).bind(due).bind(t_now).bind(t_now)
                .execute(&store.pool).await.unwrap();
        }
        sqlx::query("INSERT INTO documents (id, organization_id, worker_id, category, title, filename, content_type, size_bytes, sha256, confidential, expires_on, uploaded_by, created_at) VALUES (?, ?, ?, 'certification', 'CPR card', 'cpr.pdf', 'application/pdf', 1, 'x', 0, '2026-01-20', ?, ?)")
            .bind(new_id()).bind(owner.organization_id).bind(fx.worker).bind(owner.user_id).bind(t_now)
            .execute(&store.pool).await.unwrap();
        let t = onboarding(&store, &owner, &q("2026-01-01", "2026-01-10"))
            .await
            .unwrap();
        let kinds: Vec<Value> = t.rows.iter().map(|r| r[0].clone()).collect();
        assert!(kinds.contains(&json!("open_checklist")));
        assert!(kinds.contains(&json!("overdue_task")));
        assert!(kinds.contains(&json!("missing_document")));
        assert!(kinds.contains(&json!("expiring_document")));
        let overdue = t
            .rows
            .iter()
            .find(|r| r[0] == json!("overdue_task"))
            .unwrap();
        assert_eq!(overdue[2], json!("Sign handbook"));
        let expiring = t
            .rows
            .iter()
            .find(|r| r[0] == json!("expiring_document"))
            .unwrap();
        assert_eq!(expiring[4], json!("expires within 30 days"));
    }

    #[tokio::test]
    async fn headcount_counts_month_end_and_turnover() {
        let (store, owner) = setup().await;
        let fx = seed(&store, &owner).await;
        let t_now = now();
        // A second employee who starts in January and is terminated in February.
        let leaver = new_id();
        sqlx::query("INSERT INTO workers (id, organization_id, legal_first_name, legal_last_name, worker_type, status, legal_employer_id, start_date, end_date, created_at, updated_at) VALUES (?, ?, 'Bo', 'Fox', 'employee', 'terminated', ?, '2026-01-10', '2026-02-15', ?, ?)")
            .bind(leaver).bind(owner.organization_id).bind(fx.employer).bind(t_now).bind(t_now)
            .execute(&store.pool).await.unwrap();
        sqlx::query("INSERT INTO personnel_actions (id, organization_id, worker_id, action_type, effective_date, reason_code, change, status, requested_by, created_at, updated_at) VALUES (?, ?, ?, 'termination', '2026-02-15', 'resigned', '{}', 'applied', ?, ?, ?)")
            .bind(new_id()).bind(owner.organization_id).bind(leaver).bind(owner.user_id).bind(t_now).bind(t_now)
            .execute(&store.pool).await.unwrap();
        sqlx::query("INSERT INTO personnel_actions (id, organization_id, worker_id, action_type, effective_date, reason_code, change, status, requested_by, created_at, updated_at) VALUES (?, ?, ?, 'hire', '2026-01-10', 'new', '{}', 'applied', ?, ?, ?)")
            .bind(new_id()).bind(owner.organization_id).bind(leaver).bind(owner.user_id).bind(t_now).bind(t_now)
            .execute(&store.pool).await.unwrap();
        let t = headcount(&store, &owner, &q("2026-01-01", "2026-02-28"))
            .await
            .unwrap();
        assert_eq!(t.rows.len(), 2);
        // January: start 0, end 2 (Ann from June 2025, Bo from Jan 10); one hire.
        assert_eq!(cell(&t, 0, "month"), json!("2026-01"));
        assert_eq!(cell(&t, 0, "headcount_start"), json!(1));
        assert_eq!(cell(&t, 0, "headcount_end"), json!(2));
        assert_eq!(cell(&t, 0, "hires"), json!(1));
        // February: start 2, end 2 (Bo's end date is the 15th, so 1 at month end); one termination.
        assert_eq!(cell(&t, 1, "headcount_end"), json!(1));
        assert_eq!(cell(&t, 1, "terminations"), json!(1));
        // 1 ÷ average(2, 1) = 66.7%
        assert_eq!(cell(&t, 1, "turnover_pct"), json!(66.7));
    }

    #[tokio::test]
    async fn audit_export_has_every_section_and_is_audited() {
        let (store, owner) = setup().await;
        let fx = seed(&store, &owner).await;
        let t_now = now();
        // A revision on the entry and an audit row about the worker inside the range.
        sqlx::query("INSERT INTO time_entry_revisions (id, organization_id, entry_id, changed_by, reason, before_json, after_json, at) VALUES (?, ?, ?, ?, 'fix', '{}', '{}', ?)")
            .bind(new_id()).bind(owner.organization_id).bind(fx.entry).bind(owner.user_id).bind(t_now)
            .execute(&store.pool).await.unwrap();
        sqlx::query("INSERT INTO audit_log (id, organization_id, actor_user_id, actor_type, action, entity_type, entity_id, before_json, after_json, at) VALUES (?, ?, ?, 'user', 'update', 'worker', ?, NULL, '{\"note\":\"x\"}', ?)")
            .bind(new_id()).bind(owner.organization_id).bind(owner.user_id).bind(fx.worker).bind(ts("2026-01-06T10:00:00Z"))
            .execute(&store.pool).await.unwrap();
        let range = q("2026-01-01", "2026-01-31");
        let out = audit_export(&store, &owner, fx.worker, &range)
            .await
            .unwrap();
        let s = &out["sections"];
        assert_eq!(out["worker"], json!("Ann Lee"));
        assert_eq!(s["time_entries"].as_array().unwrap().len(), 1);
        assert_eq!(
            s["time_entries"][0]["revisions"].as_array().unwrap().len(),
            1
        );
        assert_eq!(s["timesheets"].as_array().unwrap().len(), 1);
        assert_eq!(s["timesheets"][0]["approved_by"], json!(owner.user_id));
        assert_eq!(s["pay_run_lines"].as_array().unwrap().len(), 2);
        assert_eq!(s["pay_run_lines"][0]["amount_cents"], json!(15000));
        assert_eq!(s["personnel_actions"].as_array().unwrap().len(), 0);
        assert!(s["agreements"].is_array());
        assert!(!s["audit_log"].as_array().unwrap().is_empty());
        // The export itself is in the log now.
        let (rows, _) = audit::list_page(
            &store,
            &owner,
            &audit::AuditQuery {
                entity_type: Some("worker".into()),
                entity_id: Some(fx.worker),
            },
            crate::db::Page {
                limit: 50,
                offset: 0,
            },
        )
        .await
        .unwrap();
        assert!(rows.iter().any(|r| r.action == "audit_export"));
    }

    #[tokio::test]
    async fn audit_export_refuses_agents_and_missing_permission() {
        let (store, owner) = setup().await;
        let fx = seed(&store, &owner).await;
        let range = q("2026-01-01", "2026-01-31");
        let agent = Actor {
            actor_type: ActorType::Agent,
            ..owner.clone()
        };
        assert!(matches!(
            audit_export(&store, &agent, fx.worker, &range).await,
            Err(Error::Forbidden(_))
        ));
        // Payroll admins can read reports but not the audit log.
        let payroll =
            actor_with(&store, &owner, &[hrms_core::auth::AccessRole::PayrollAdmin]).await;
        assert!(matches!(
            audit_export(&store, &payroll, fx.worker, &range).await,
            Err(Error::Forbidden(_))
        ));
    }

    #[tokio::test]
    async fn audit_export_unknown_worker_is_not_found() {
        let (store, owner) = setup().await;
        seed(&store, &owner).await;
        assert!(matches!(
            audit_export(&store, &owner, new_id(), &q("2026-01-01", "2026-01-31")).await,
            Err(Error::NotFound("worker"))
        ));
    }

    #[test]
    fn hourly_rate_rules() {
        let hourly = json!({"basis": "hourly", "amount": 1800}).to_string();
        let per_shift = json!({"basis": "per_shift", "amount": 9000}).to_string();
        assert_eq!(hourly_rate(Some(&hourly), "salary", None), 1800);
        assert_eq!(hourly_rate(Some(&per_shift), "hourly", Some(2000)), 0);
        assert_eq!(hourly_rate(Some("not json"), "hourly", Some(2000)), 2000);
        assert_eq!(hourly_rate(None, "hourly", Some(2000)), 2000);
        assert_eq!(hourly_rate(None, "per_shift", Some(2000)), 0);
        assert_eq!(hourly_rate(None, "hourly", None), 0);
    }

    #[test]
    fn utc_helper_round_trips() {
        assert_eq!(
            Utc.with_ymd_and_hms(2026, 1, 5, 9, 0, 0).unwrap(),
            ts("2026-01-05T09:00:00Z")
        );
    }
}
