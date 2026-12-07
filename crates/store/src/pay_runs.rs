//! Pay runs (WP-404, PRL-2, PRL-3, PRL-8). Pure rules live in `hrms_core::pay_runs` and `hrms_core::pay_calc`.
//!
//! Permissions: create, build and lock need `PayManage`. List and detail need `PayRead`. A worker reads their own
//! lines of a run once it is locked (`GET /me/pay`, `worker_detail`).
//!
//! Build gathers, for every worker of the legal employer who is active in the period (or has time, approved inputs or
//! approved work logs in it), the period's inputs and calls `pay_calc::calculate`. Retro lines are added from the
//! worker's last three locked runs. Lock recalculates from scratch and refuses (Conflict) when the result differs from
//! the stored run, so a run never locks a number nobody reviewed.
//!
//! Reads never hold a pool connection while a service call runs (the in-memory test pool has one connection), and the
//! write transaction is opened only after every read is done. Inside it, only the `*_in_tx` helpers run.
use std::collections::BTreeMap;

use chrono::{DateTime, NaiveDate, Utc};
use hrms_core::agreements::{PayLine, PayLineInput};
use hrms_core::auth::{Actor, Permission};
use hrms_core::ids::new_id;
use hrms_core::money::Cents;
use hrms_core::notifications::NewNotification;
use hrms_core::overtime::WeekResult;
use hrms_core::pay_calc::{
    self, CalcInput, EarningType, InputKind as CalcKind, InputRow, PayLineOut, WorkLogRow,
    WorkedShift,
};
use hrms_core::pay_inputs::{InputKind as StoredKind, PayInput};
use hrms_core::pay_periods::{Frequency, PayPeriod, PeriodStatus};
use hrms_core::pay_runs::*;
use hrms_core::time::Minutes;
use hrms_core::workers::{FlsaStatus, WorkerType};
use hrms_core::{Error, Result};
use serde_json::json;
use uuid::Uuid;

use crate::Store;
use crate::agreements;
use crate::audit;
use crate::db::{Tx, db_err, now};
use crate::notifications;
use crate::pay_inputs;
use crate::pay_periods;
use crate::time_entries;
use crate::time_off;
use crate::time_off_requests;
use crate::timesheets;
use crate::webhooks::emit;

const RUN: &str = "pay_run";
const PERIOD: &str = "pay_period";
const WORKER: &str = "pay_run_worker";

const RUN_COLS: &str = "id, organization_id, pay_period_id, legal_employer_id, status, gross_cents, worker_count, created_by, locked_by, locked_at, notes, created_at, updated_at";
const PERIOD_COLS: &str =
    "id, organization_id, schedule_id, start_date, end_date, pay_date, status, created_at";
const WORKER_COLS: &str =
    "worker_id, worker_type, gross_cents, worked_minutes, agreement_id, warnings, weeks";
const LINE_COLS: &str = "id, pay_run_id, worker_id, position, earning, role_id, minutes, quantity, rate_cents, amount_cents, explanation, source_ids, for_period_id";

// ---------- rows ----------

#[derive(sqlx::FromRow)]
struct RunRow {
    id: Uuid,
    organization_id: Uuid,
    pay_period_id: Uuid,
    legal_employer_id: Uuid,
    status: String,
    gross_cents: i64,
    worker_count: i32,
    created_by: Uuid,
    locked_by: Option<Uuid>,
    locked_at: Option<DateTime<Utc>>,
    notes: Option<String>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl TryFrom<RunRow> for PayRun {
    type Error = Error;
    fn try_from(r: RunRow) -> Result<Self> {
        Ok(PayRun {
            id: r.id,
            organization_id: r.organization_id,
            pay_period_id: r.pay_period_id,
            legal_employer_id: r.legal_employer_id,
            status: PayRunStatus::parse(&r.status)
                .ok_or_else(|| Error::internal(format!("unknown pay run status {}", r.status)))?,
            gross_total: Cents(r.gross_cents),
            worker_count: r.worker_count,
            created_by: r.created_by,
            locked_by: r.locked_by,
            locked_at: r.locked_at,
            notes: r.notes,
            created_at: r.created_at,
            updated_at: r.updated_at,
        })
    }
}

#[derive(sqlx::FromRow)]
struct PeriodRow {
    id: Uuid,
    organization_id: Uuid,
    schedule_id: Uuid,
    start_date: NaiveDate,
    end_date: NaiveDate,
    pay_date: NaiveDate,
    status: String,
    created_at: DateTime<Utc>,
}

impl TryFrom<PeriodRow> for PayPeriod {
    type Error = Error;
    fn try_from(r: PeriodRow) -> Result<Self> {
        Ok(PayPeriod {
            id: r.id,
            organization_id: r.organization_id,
            schedule_id: r.schedule_id,
            start_date: r.start_date,
            end_date: r.end_date,
            pay_date: r.pay_date,
            status: PeriodStatus::parse(&r.status)
                .ok_or_else(|| Error::internal(format!("unknown period status {}", r.status)))?,
            created_at: r.created_at,
        })
    }
}

#[derive(sqlx::FromRow)]
struct WorkerRow {
    worker_id: Uuid,
    worker_type: String,
    gross_cents: i64,
    worked_minutes: i64,
    agreement_id: Option<Uuid>,
    warnings: String,
    weeks: String,
}

#[derive(sqlx::FromRow)]
struct LineRow {
    id: Uuid,
    pay_run_id: Uuid,
    worker_id: Uuid,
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
}

/// The stored form of a line, read back as the pure type (the store never writes `PayLineOut` as JSON).
fn line_out(r: &LineRow) -> Result<PayLineOut> {
    let earning =
        serde_json::from_value::<EarningType>(serde_json::Value::String(r.earning.clone()))
            .map_err(Error::internal)?;
    Ok(PayLineOut {
        earning,
        role_id: r.role_id,
        minutes: r.minutes.map(Minutes),
        quantity: r.quantity,
        rate: r.rate_cents.map(Cents),
        amount: Cents(r.amount_cents),
        explanation: r.explanation.clone(),
        source_ids: serde_json::from_str(&r.source_ids).map_err(Error::internal)?,
    })
}

impl TryFrom<LineRow> for PayRunLine {
    type Error = Error;
    fn try_from(r: LineRow) -> Result<Self> {
        Ok(PayRunLine {
            id: r.id,
            pay_run_id: r.pay_run_id,
            worker_id: r.worker_id,
            position: i32::try_from(r.position).map_err(Error::internal)?,
            for_period_id: r.for_period_id,
            line: line_out(&r)?,
        })
    }
}

/// An approved work log as the calculation reads it: `(id, work_date, role, quantity, minutes, amount_cents)`.
type WorkLogSql = (
    Uuid,
    NaiveDate,
    Option<Uuid>,
    Option<i64>,
    Option<i64>,
    Option<i64>,
);

/// The text the `earning` column stores: the enum's snake_case name.
fn earning_text(e: EarningType) -> Result<String> {
    let v = serde_json::to_value(e).map_err(Error::internal)?;
    v.as_str()
        .map(str::to_string)
        .ok_or_else(|| Error::internal("earning is not a string"))
}

fn worker_type_of(s: &str) -> Result<WorkerType> {
    WorkerType::parse(s).ok_or_else(|| Error::internal(format!("unknown worker type {s}")))
}

fn worker_total(r: &WorkerRow) -> Result<WorkerTotal> {
    Ok(WorkerTotal {
        worker_id: r.worker_id,
        worker_type: worker_type_of(&r.worker_type)?,
        gross: Cents(r.gross_cents),
        worked_minutes: Minutes(r.worked_minutes),
        warnings: serde_json::from_str(&r.warnings).map_err(Error::internal)?,
    })
}

// ---------- loads ----------

async fn load_run(store: &Store, org: Uuid, id: Uuid) -> Result<PayRun> {
    sqlx::query_as::<_, RunRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {RUN_COLS} FROM pay_runs WHERE organization_id = ? AND id = ?"
    )))
    .bind(org)
    .bind(id)
    .fetch_optional(&store.pool)
    .await
    .map_err(db_err)?
    .ok_or(Error::NotFound(RUN))?
    .try_into()
}

async fn load_period(store: &Store, org: Uuid, id: Uuid) -> Result<PayPeriod> {
    sqlx::query_as::<_, PeriodRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {PERIOD_COLS} FROM pay_periods WHERE organization_id = ? AND id = ?"
    )))
    .bind(org)
    .bind(id)
    .fetch_optional(&store.pool)
    .await
    .map_err(db_err)?
    .ok_or(Error::NotFound(PERIOD))?
    .try_into()
}

/// A worker as pay needs them. `state` is the home location's state, else the legal employer's.
struct PayWorker {
    id: Uuid,
    employer_id: Uuid,
    worker_type: WorkerType,
    flsa: Option<FlsaStatus>,
    state: String,
}

async fn load_pay_worker(store: &Store, org: Uuid, id: Uuid) -> Result<PayWorker> {
    let row: (Uuid, Uuid, String, Option<String>, String) = sqlx::query_as(
        "SELECT w.id, w.legal_employer_id, w.worker_type, w.flsa_status,
                COALESCE(l.address_state, e.address_state)
         FROM workers w
         JOIN legal_employers e ON e.id = w.legal_employer_id
         LEFT JOIN work_locations l ON l.id = w.home_location_id
         WHERE w.organization_id = ? AND w.id = ?",
    )
    .bind(org)
    .bind(id)
    .fetch_optional(&store.pool)
    .await
    .map_err(db_err)?
    .ok_or(Error::NotFound("worker"))?;
    Ok(PayWorker {
        id: row.0,
        employer_id: row.1,
        worker_type: worker_type_of(&row.2)?,
        flsa: match row.3 {
            Some(s) => Some(
                FlsaStatus::parse(&s)
                    .ok_or_else(|| Error::internal(format!("unknown flsa status {s}")))?,
            ),
            None => None,
        },
        state: row.4,
    })
}

/// Workers of the employer to pay for the period: those active at any time in it (not candidates), plus anyone with
/// time, approved inputs or approved work logs in it.
async fn candidate_ids(
    store: &Store,
    org: Uuid,
    employer: Uuid,
    period: &PayPeriod,
) -> Result<Vec<Uuid>> {
    let (start, end) = (period.start_date, period.end_date);
    sqlx::query_scalar(
        "SELECT w.id FROM workers w
         WHERE w.organization_id = ? AND w.legal_employer_id = ? AND (
            (w.status <> 'candidate'
                AND (w.start_date IS NULL OR w.start_date <= ?)
                AND (w.end_date IS NULL OR w.end_date >= ?))
            OR w.id IN (SELECT worker_id FROM time_entries
                        WHERE organization_id = ? AND voided = 0 AND work_date BETWEEN ? AND ?)
            OR w.id IN (SELECT worker_id FROM pay_inputs
                        WHERE organization_id = ? AND status = 'approved' AND date BETWEEN ? AND ?)
            OR w.id IN (SELECT worker_id FROM work_logs
                        WHERE organization_id = ? AND status = 'approved' AND work_date BETWEEN ? AND ?))
         ORDER BY w.legal_last_name, w.legal_first_name, w.id",
    )
    .bind(org)
    .bind(employer)
    .bind(end)
    .bind(start)
    .bind(org)
    .bind(start)
    .bind(end)
    .bind(org)
    .bind(start)
    .bind(end)
    .bind(org)
    .bind(start)
    .bind(end)
    .fetch_all(&store.pool)
    .await
    .map_err(db_err)
}

async fn periods_per_year(store: &Store, org: Uuid, schedule: Uuid) -> Result<u32> {
    let freq: String = sqlx::query_scalar(
        "SELECT frequency FROM pay_schedules WHERE organization_id = ? AND id = ?",
    )
    .bind(org)
    .bind(schedule)
    .fetch_one(&store.pool)
    .await
    .map_err(db_err)?;
    let f = Frequency::parse(&freq)
        .ok_or_else(|| Error::internal(format!("unknown frequency {freq}")))?;
    Ok(match f {
        Frequency::Weekly => 52,
        Frequency::Biweekly => 26,
        Frequency::SemiMonthly => 24,
        Frequency::Monthly => 12,
    })
}

/// Holidays for the period. A holiday for this employer overrides one for every employer on the same date.
async fn holidays_in(
    store: &Store,
    org: Uuid,
    employer: Uuid,
    start: NaiveDate,
    end: NaiveDate,
) -> Result<Vec<(NaiveDate, bool)>> {
    let rows: Vec<(NaiveDate, bool, Option<Uuid>)> = sqlx::query_as(
        "SELECT date, paid, legal_employer_id FROM holidays
         WHERE organization_id = ? AND date BETWEEN ? AND ?
           AND (legal_employer_id IS NULL OR legal_employer_id = ?)",
    )
    .bind(org)
    .bind(start)
    .bind(end)
    .bind(employer)
    .fetch_all(&store.pool)
    .await
    .map_err(db_err)?;
    let mut by_date: BTreeMap<NaiveDate, bool> = BTreeMap::new();
    for (d, paid, _) in rows.iter().filter(|r| r.2.is_none()) {
        by_date.insert(*d, *paid);
    }
    for (d, paid, _) in rows.iter().filter(|r| r.2.is_some()) {
        by_date.insert(*d, *paid);
    }
    Ok(by_date.into_iter().collect())
}

/// The workweeks computed for the worker in the previous period's run, for the overtime of a week that spans both.
async fn prior_weeks(
    store: &Store,
    org: Uuid,
    worker: Uuid,
    period: &PayPeriod,
) -> Result<Vec<WeekResult>> {
    let Some(prev_end) = period.start_date.pred_opt() else {
        return Ok(Vec::new());
    };
    let weeks: Option<String> = sqlx::query_scalar(
        "SELECT pw.weeks FROM pay_run_workers pw
         JOIN pay_runs r ON r.id = pw.pay_run_id AND r.organization_id = pw.organization_id
         JOIN pay_periods p ON p.id = r.pay_period_id
         WHERE pw.organization_id = ? AND pw.worker_id = ? AND p.schedule_id = ? AND p.end_date = ?
         ORDER BY r.created_at, r.id LIMIT 1",
    )
    .bind(org)
    .bind(worker)
    .bind(period.schedule_id)
    .bind(prev_end)
    .fetch_optional(&store.pool)
    .await
    .map_err(db_err)?;
    let Some(json) = weeks else {
        return Ok(Vec::new());
    };
    let summaries: Vec<WeekSummary> = serde_json::from_str(&json).map_err(Error::internal)?;
    Ok(summaries.iter().map(WeekResult::from).collect())
}

/// Maps a stored pay input to the calculation's input row. Commission sales carry their revenue as the amount.
fn calc_input(id: Uuid, date: NaiveDate, kind: &StoredKind, amount: Option<Cents>) -> InputRow {
    match kind {
        StoredKind::CommissionSale { basis, revenue, .. } => (
            id,
            date,
            CalcKind::CommissionSale {
                base: *basis,
                role_id: None,
            },
            Some(*revenue),
        ),
        StoredKind::Units {
            role_id, quantity, ..
        } => (
            id,
            date,
            CalcKind::Units {
                role_id: *role_id,
                quantity: *quantity,
            },
            None,
        ),
        StoredKind::Bonus { discretionary } => (
            id,
            date,
            CalcKind::Bonus {
                non_discretionary: !discretionary,
            },
            amount,
        ),
        StoredKind::Reimbursement { .. } => (id, date, CalcKind::Reimbursement, amount),
        StoredKind::Adjustment => (id, date, CalcKind::Adjustment, amount),
    }
}

/// The inputs a locked run included for this worker (used to recalculate that period for retro pay).
async fn included_inputs(
    store: &Store,
    org: Uuid,
    worker: Uuid,
    run: Uuid,
) -> Result<Vec<InputRow>> {
    let rows: Vec<(Uuid, NaiveDate, String, Option<i64>)> = sqlx::query_as(
        "SELECT id, date, kind, amount_cents FROM pay_inputs
         WHERE organization_id = ? AND worker_id = ? AND pay_run_id = ? AND status = 'included'
         ORDER BY date, created_at, id",
    )
    .bind(org)
    .bind(worker)
    .bind(run)
    .fetch_all(&store.pool)
    .await
    .map_err(db_err)?;
    rows.into_iter()
        .map(|(id, date, kind, amount)| {
            let kind: StoredKind = serde_json::from_str(&kind).map_err(Error::internal)?;
            Ok(calc_input(id, date, &kind, amount.map(Cents)))
        })
        .collect()
}

fn line_input(l: &PayLine) -> PayLineInput {
    PayLineInput {
        role_id: l.role_id,
        basis: l.basis,
        amount: l.amount,
        unit_label: l.unit_label.clone(),
        commission_bps: l.commission_bps,
        commission_base: l.commission_base,
        draw: l.draw,
        overtime_eligible: l.overtime_eligible,
        description: l.description.clone(),
    }
}

// ---------- calculation ----------

/// Where a period's pay inputs come from: approved inputs (a build) or the inputs a locked run included (a retro
/// recalculation of that period).
#[derive(Clone, Copy)]
enum InputSource {
    Approved,
    IncludedIn(Uuid),
}

/// One worker's computed pay for one period, before it is stored.
struct Computed {
    worker_id: Uuid,
    worker_type: WorkerType,
    /// The agreement version used: its id and effective date.
    agreement: Option<(Uuid, NaiveDate)>,
    worked: Minutes,
    warnings: Vec<String>,
    weeks: Vec<WeekResult>,
    lines: Vec<(PayLineOut, Option<Uuid>)>,
    gross: Cents,
    /// Approved pay inputs this calculation used (marked included at lock).
    input_ids: Vec<Uuid>,
    /// Approved timesheets of this worker for the period (locked at lock).
    timesheet_ids: Vec<Uuid>,
    /// Time entries that are not paid because their timesheet is not approved.
    unapproved_entries: usize,
}

/// Calculates one worker's pay for one period from the database. Retro lines are not included.
async fn compute_period(
    store: &Store,
    actor: &Actor,
    w: &PayWorker,
    period: &PayPeriod,
    source: InputSource,
) -> Result<Computed> {
    let org = actor.organization_id;
    let (start, end) = (period.start_date, period.end_date);
    let is_employee = w.worker_type == WorkerType::Employee;
    let mut warnings = Vec::new();

    let agreement = agreements::current_agreement(store, actor, w.id, end).await?;
    if agreement.is_none() {
        warnings.push("no compensation agreement is in force on the period end".to_string());
    }
    let agreement_lines: Vec<PayLineInput> = agreement
        .as_ref()
        .map(|a| a.lines.iter().map(line_input).collect())
        .unwrap_or_default();

    let mut worked_shifts = Vec::new();
    let mut worked = Minutes(0);
    let mut timesheet_ids = Vec::new();
    let mut unapproved_entries = 0usize;
    if is_employee {
        let sheet: Option<(Uuid, String)> = sqlx::query_as(
            "SELECT id, status FROM timesheets
             WHERE organization_id = ? AND worker_id = ? AND pay_period_id = ?",
        )
        .bind(org)
        .bind(w.id)
        .bind(period.id)
        .fetch_optional(&store.pool)
        .await
        .map_err(db_err)?;
        let entries: Vec<_> = time_entries::list_entries(store, actor, Some(w.id), start, end)
            .await?
            .into_iter()
            .filter(|v| !v.entry.voided)
            .collect();
        match sheet {
            Some((id, status)) if status == "approved" || status == "locked" => {
                if status == "approved" {
                    timesheet_ids.push(id);
                }
                for v in entries {
                    if let Some(m) = v.worked_minutes {
                        worked += m;
                        worked_shifts.push(WorkedShift {
                            id: v.entry.id,
                            date: v.entry.work_date,
                            role_id: v.entry.role_id,
                            minutes: m,
                            pay_override: None,
                        });
                    }
                }
            }
            other => {
                unapproved_entries = entries.len();
                warnings.push(match other {
                    Some((_, status)) => {
                        format!("timesheet is {status}, not approved: its time is not paid")
                    }
                    None => "no approved timesheet for this period".to_string(),
                });
            }
        }
    }

    let work_logs: Vec<WorkLogRow> = if is_employee {
        Vec::new()
    } else {
        let rows: Vec<WorkLogSql> = sqlx::query_as(
            "SELECT id, work_date, role_id, quantity, minutes, amount_cents FROM work_logs
                 WHERE organization_id = ? AND worker_id = ? AND status = 'approved'
                   AND work_date BETWEEN ? AND ?
                 ORDER BY work_date, created_at, id",
        )
        .bind(org)
        .bind(w.id)
        .bind(start)
        .bind(end)
        .fetch_all(&store.pool)
        .await
        .map_err(db_err)?;
        rows.into_iter()
            .map(|(id, d, role, qty, mins, amount)| {
                (id, d, role, qty, mins.map(Minutes), amount.map(Cents))
            })
            .collect()
    };

    let (inputs, input_ids) = match source {
        InputSource::Approved => {
            let approved: Vec<PayInput> =
                pay_inputs::approved_for_period(store, org, w.id, start, end).await?;
            let ids = approved.iter().map(|p| p.id).collect();
            let rows = approved
                .iter()
                .map(|p| calc_input(p.id, p.date, &p.kind, p.amount))
                .collect();
            (rows, ids)
        }
        InputSource::IncludedIn(run) => (included_inputs(store, org, w.id, run).await?, Vec::new()),
    };

    let time_off: Vec<(NaiveDate, Minutes, bool)> = if is_employee {
        time_off_requests::approved_minutes_in_range(store, org, w.id, start, end)
            .await?
            .into_iter()
            .map(|(d, _, m, paid)| (d, Minutes(m), paid))
            .collect()
    } else {
        Vec::new()
    };

    let input = CalcInput {
        worker_type: w.worker_type,
        flsa: w.flsa,
        state: w.state.clone(),
        period: (start, end),
        agreement_lines,
        worked: worked_shifts,
        work_logs,
        inputs,
        time_off,
        holidays: holidays_in(store, org, w.employer_id, start, end).await?,
        periods_per_year: periods_per_year(store, org, period.schedule_id).await?,
        prior_weeks: prior_weeks(store, org, w.id, period).await?,
    };
    let res = pay_calc::calculate(&input);
    warnings.extend(res.warnings);

    Ok(Computed {
        worker_id: w.id,
        worker_type: w.worker_type,
        agreement: agreement.map(|a| (a.id, a.effective_date)),
        worked,
        warnings,
        weeks: res.weeks,
        lines: res.lines.into_iter().map(|l| (l, None)).collect(),
        gross: res.gross,
        input_ids,
        timesheet_ids,
        unapproved_entries,
    })
}

/// Retro pay for one worker. Each of the worker's last three locked runs (other than `run_id`) is recalculated under
/// the agreement versions in force now. What the period already paid is its own lines plus any retro lines already
/// paid for it, so nothing is paid twice. A positive difference becomes one retro line; a negative one is a warning.
async fn retro_for(
    store: &Store,
    actor: &Actor,
    run_id: Uuid,
    w: &PayWorker,
) -> Result<(Vec<(PayLineOut, Option<Uuid>)>, Vec<String>)> {
    let org = actor.organization_id;
    let prior: Vec<(Uuid, Uuid, Option<Uuid>)> = sqlx::query_as(
        "SELECT r.id, r.pay_period_id, pw.agreement_id FROM pay_run_workers pw
         JOIN pay_runs r ON r.id = pw.pay_run_id AND r.organization_id = pw.organization_id
         WHERE pw.organization_id = ? AND pw.worker_id = ?
           AND r.status IN ('locked', 'exported') AND r.id <> ?
         ORDER BY r.locked_at DESC, r.id LIMIT 3",
    )
    .bind(org)
    .bind(w.id)
    .bind(run_id)
    .fetch_all(&store.pool)
    .await
    .map_err(db_err)?;

    let mut lines = Vec::new();
    let mut warnings = Vec::new();
    for (prior_run, prior_period_id, prior_agreement) in prior {
        let period = load_period(store, org, prior_period_id).await?;
        let dates = (period.start_date, period.end_date);

        let own_paid: i64 = sqlx::query_scalar(
            "SELECT COALESCE(SUM(amount_cents), 0) FROM pay_run_lines
             WHERE organization_id = ? AND pay_run_id = ? AND worker_id = ? AND earning <> 'retro'",
        )
        .bind(org)
        .bind(prior_run)
        .bind(w.id)
        .fetch_one(&store.pool)
        .await
        .map_err(db_err)?;
        let retro_paid: i64 = sqlx::query_scalar(
            "SELECT COALESCE(SUM(l.amount_cents), 0) FROM pay_run_lines l
             JOIN pay_runs r ON r.id = l.pay_run_id AND r.organization_id = l.organization_id
             WHERE l.organization_id = ? AND l.worker_id = ? AND l.earning = 'retro'
               AND l.for_period_id = ? AND r.status IN ('locked', 'exported')",
        )
        .bind(org)
        .bind(w.id)
        .bind(period.id)
        .fetch_one(&store.pool)
        .await
        .map_err(db_err)?;

        let recalc =
            compute_period(store, actor, w, &period, InputSource::IncludedIn(prior_run)).await?;
        match retro_outcome(recalc.gross, Cents(own_paid + retro_paid)) {
            RetroOutcome::Unchanged => {}
            RetroOutcome::Add(amount) => {
                // A new agreement version explains the difference when it is not the one the period used.
                let effective = recalc
                    .agreement
                    .and_then(|(id, eff)| (Some(id) != prior_agreement).then_some(eff));
                lines.push((
                    PayLineOut {
                        earning: EarningType::Retro,
                        role_id: None,
                        minutes: None,
                        quantity: None,
                        rate: None,
                        amount,
                        explanation: retro_explanation(effective, dates, amount),
                        source_ids: vec![prior_run],
                    },
                    Some(period.id),
                ));
            }
            RetroOutcome::Reduce(amount) => {
                warnings.push(retro_reduction_warning(dates, amount));
            }
        }
    }
    Ok((lines, warnings))
}

/// Computes every worker's pay for the run's period, retro included. Reads only.
async fn compute_run(
    store: &Store,
    actor: &Actor,
    run_id: Uuid,
    employer: Uuid,
    period: &PayPeriod,
) -> Result<Vec<Computed>> {
    let org = actor.organization_id;
    let mut out = Vec::new();
    for id in candidate_ids(store, org, employer, period).await? {
        let w = load_pay_worker(store, org, id).await?;
        let mut c = compute_period(store, actor, &w, period, InputSource::Approved).await?;
        let (retro, retro_warnings) = retro_for(store, actor, run_id, &w).await?;
        let retro_total: i64 = retro.iter().map(|(l, _)| l.amount.0).sum();
        c.gross = Cents(c.gross.0 + retro_total);
        c.lines.extend(retro);
        c.warnings.extend(retro_warnings);
        out.push(c);
    }
    Ok(out)
}

// ---------- writes ----------

async fn insert_worker(
    tx: &mut Tx,
    org: Uuid,
    run: Uuid,
    c: &Computed,
    t: DateTime<Utc>,
) -> Result<()> {
    let weeks: Vec<WeekSummary> = c.weeks.iter().map(WeekSummary::from).collect();
    sqlx::query(
        "INSERT INTO pay_run_workers (id, organization_id, pay_run_id, worker_id, worker_type, gross_cents,
            worked_minutes, agreement_id, warnings, weeks, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(new_id())
    .bind(org)
    .bind(run)
    .bind(c.worker_id)
    .bind(c.worker_type.as_str())
    .bind(c.gross.0)
    .bind(c.worked.0)
    .bind(c.agreement.map(|a| a.0))
    .bind(serde_json::to_string(&c.warnings).map_err(Error::internal)?)
    .bind(serde_json::to_string(&weeks).map_err(Error::internal)?)
    .bind(t)
    .execute(&mut **tx)
    .await
    .map_err(db_err)?;
    for (pos, (line, for_period)) in c.lines.iter().enumerate() {
        sqlx::query(
            "INSERT INTO pay_run_lines (id, organization_id, pay_run_id, worker_id, position, earning, role_id,
                minutes, quantity, rate_cents, amount_cents, explanation, source_ids, for_period_id, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(new_id())
        .bind(org)
        .bind(run)
        .bind(c.worker_id)
        .bind(i64::try_from(pos).map_err(Error::internal)?)
        .bind(earning_text(line.earning)?)
        .bind(line.role_id)
        .bind(line.minutes.map(|m| m.0))
        .bind(line.quantity)
        .bind(line.rate.map(|r| r.0))
        .bind(line.amount.0)
        .bind(&line.explanation)
        .bind(serde_json::to_string(&line.source_ids).map_err(Error::internal)?)
        .bind(for_period)
        .bind(t)
        .execute(&mut **tx)
        .await
        .map_err(db_err)?;
    }
    Ok(())
}

fn detail_of(run: &PayRun, computed: &[Computed]) -> PayRunDetail {
    PayRunDetail {
        run: run.clone(),
        workers: computed
            .iter()
            .map(|c| WorkerTotal {
                worker_id: c.worker_id,
                worker_type: c.worker_type,
                gross: c.gross,
                worked_minutes: c.worked,
                warnings: c.warnings.clone(),
            })
            .collect(),
    }
}

/// Creates a draft pay run for a pay period. The legal employer comes from the period's schedule. One run per period
/// and legal employer (Conflict otherwise). Needs `PayManage`.
pub async fn create(store: &Store, actor: &Actor, input: NewPayRun) -> Result<PayRun> {
    actor.require(Permission::PayManage)?;
    validate_new_pay_run(&input)?;
    let org = actor.organization_id;
    let period = load_period(store, org, input.pay_period_id).await?;
    let employer: Uuid = sqlx::query_scalar(
        "SELECT legal_employer_id FROM pay_schedules WHERE organization_id = ? AND id = ?",
    )
    .bind(org)
    .bind(period.schedule_id)
    .fetch_one(&store.pool)
    .await
    .map_err(db_err)?;
    let t = now();
    let run = PayRun {
        id: new_id(),
        organization_id: org,
        pay_period_id: period.id,
        legal_employer_id: employer,
        status: PayRunStatus::Draft,
        gross_total: Cents(0),
        worker_count: 0,
        created_by: actor.user_id,
        locked_by: None,
        locked_at: None,
        notes: input
            .notes
            .map(|n| n.trim().to_string())
            .filter(|n| !n.is_empty()),
        created_at: t,
        updated_at: t,
    };
    let mut tx = store.begin().await?;
    let existing: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM pay_runs
         WHERE organization_id = ? AND pay_period_id = ? AND legal_employer_id = ?",
    )
    .bind(org)
    .bind(period.id)
    .bind(employer)
    .fetch_one(&mut *tx)
    .await
    .map_err(db_err)?;
    if existing > 0 {
        return Err(Error::Conflict(
            "a pay run already exists for this pay period".into(),
        ));
    }
    sqlx::query(
        "INSERT INTO pay_runs (id, organization_id, pay_period_id, legal_employer_id, status, gross_cents,
            worker_count, created_by, locked_by, locked_at, notes, created_at, updated_at)
         VALUES (?, ?, ?, ?, 'draft', 0, 0, ?, NULL, NULL, ?, ?, ?)",
    )
    .bind(run.id)
    .bind(org)
    .bind(run.pay_period_id)
    .bind(run.legal_employer_id)
    .bind(run.created_by)
    .bind(&run.notes)
    .bind(t)
    .bind(t)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    audit::record(
        &mut tx,
        actor,
        "create",
        RUN,
        run.id,
        None::<&()>,
        Some(&run),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(run)
}

/// Builds (or rebuilds) a draft or review run: every worker's lines, warnings and retro. The run moves to review.
/// Needs `PayManage`.
pub async fn build(store: &Store, actor: &Actor, id: Uuid) -> Result<PayRunDetail> {
    actor.require(Permission::PayManage)?;
    let org = actor.organization_id;
    let before = load_run(store, org, id).await?;
    if !can_build(before.status) {
        return Err(Error::Conflict(
            "only a draft or review pay run can be built".into(),
        ));
    }
    let period = load_period(store, org, before.pay_period_id).await?;
    let computed = compute_run(store, actor, id, before.legal_employer_id, &period).await?;

    let t = now();
    let after = PayRun {
        status: PayRunStatus::Review,
        gross_total: Cents(computed.iter().map(|c| c.gross.0).sum()),
        worker_count: i32::try_from(computed.len()).map_err(Error::internal)?,
        updated_at: t,
        ..before.clone()
    };
    let mut tx = store.begin().await?;
    sqlx::query("DELETE FROM pay_run_lines WHERE organization_id = ? AND pay_run_id = ?")
        .bind(org)
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
    sqlx::query("DELETE FROM pay_run_workers WHERE organization_id = ? AND pay_run_id = ?")
        .bind(org)
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
    for c in &computed {
        insert_worker(&mut tx, org, id, c, t).await?;
    }
    let changed = sqlx::query(
        "UPDATE pay_runs SET status = 'review', gross_cents = ?, worker_count = ?, updated_at = ?
         WHERE organization_id = ? AND id = ? AND status IN ('draft', 'review')",
    )
    .bind(after.gross_total.0)
    .bind(after.worker_count)
    .bind(t)
    .bind(org)
    .bind(id)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?
    .rows_affected();
    if changed != 1 {
        return Err(Error::Conflict(
            "the pay run changed; reload it and try again".into(),
        ));
    }
    audit::record(
        &mut tx,
        actor,
        "build",
        RUN,
        id,
        Some(&before),
        Some(&after),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(detail_of(&after, &computed))
}

/// Stored state of one worker in a run, for the lock check.
struct StoredWorker {
    worker_id: Uuid,
    gross: Cents,
    worked: Minutes,
    agreement: Option<Uuid>,
    lines: Vec<(PayLineOut, Option<Uuid>)>,
}

async fn load_stored(store: &Store, org: Uuid, run: Uuid) -> Result<Vec<StoredWorker>> {
    let workers: Vec<WorkerRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {WORKER_COLS} FROM pay_run_workers WHERE organization_id = ? AND pay_run_id = ?"
    )))
    .bind(org)
    .bind(run)
    .fetch_all(&store.pool)
    .await
    .map_err(db_err)?;
    let mut out = Vec::with_capacity(workers.len());
    for w in workers {
        let lines: Vec<LineRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "SELECT {LINE_COLS} FROM pay_run_lines
             WHERE organization_id = ? AND pay_run_id = ? AND worker_id = ? ORDER BY position"
        )))
        .bind(org)
        .bind(run)
        .bind(w.worker_id)
        .fetch_all(&store.pool)
        .await
        .map_err(db_err)?;
        out.push(StoredWorker {
            worker_id: w.worker_id,
            gross: Cents(w.gross_cents),
            worked: Minutes(w.worked_minutes),
            agreement: w.agreement_id,
            lines: lines
                .iter()
                .map(|l| Ok((line_out(l)?, l.for_period_id)))
                .collect::<Result<_>>()?,
        });
    }
    Ok(out)
}

/// True when a fresh calculation matches what the run stored, worker by worker and line by line.
fn matches_stored(fresh: &[Computed], stored: &[StoredWorker]) -> bool {
    fresh.len() == stored.len()
        && fresh.iter().all(|c| {
            stored.iter().any(|s| {
                s.worker_id == c.worker_id
                    && s.gross == c.gross
                    && s.worked == c.worked
                    && s.agreement == c.agreement.map(|a| a.0)
                    && s.lines == c.lines
            })
        })
}

/// Locks a run in review: locks approved timesheets and their entries, marks the inputs included, closes the period,
/// accrues time off for the hours worked, emits `payrun.locked` and tells each worker with a user. Refuses (Conflict)
/// when the run is stale: the recalculation differs from what was built, or a timesheet with time is not approved.
/// Needs `PayManage`.
pub async fn lock(store: &Store, actor: &Actor, id: Uuid) -> Result<PayRun> {
    actor.require(Permission::PayManage)?;
    let org = actor.organization_id;
    let before = load_run(store, org, id).await?;
    if !can_lock(before.status) {
        return Err(Error::Conflict(
            "only a pay run in review can be locked".into(),
        ));
    }
    let period = load_period(store, org, before.pay_period_id).await?;
    let fresh = compute_run(store, actor, id, before.legal_employer_id, &period).await?;
    let stored = load_stored(store, org, id).await?;
    if !matches_stored(&fresh, &stored) {
        return Err(Error::Conflict(
            "the pay run is out of date: build it again before locking".into(),
        ));
    }
    if fresh.iter().any(|c| c.unapproved_entries > 0) {
        return Err(Error::Conflict(
            "a timesheet with time in this period is not approved".into(),
        ));
    }

    let worker_ids: Vec<Uuid> = fresh.iter().map(|c| c.worker_id).collect();
    let mut timesheet_ids: Vec<Uuid> = fresh
        .iter()
        .flat_map(|c| c.timesheet_ids.iter().copied())
        .collect();
    let input_ids: Vec<Uuid> = fresh
        .iter()
        .flat_map(|c| c.input_ids.iter().copied())
        .collect();
    timesheet_ids.sort();

    let t = now();
    let after = PayRun {
        status: PayRunStatus::Locked,
        locked_by: Some(actor.user_id),
        locked_at: Some(t),
        updated_at: t,
        ..before.clone()
    };
    let mut tx = store.begin().await?;
    // An approval since the build would be locked without being paid: check again under the write lock.
    let approved_now: Vec<(Uuid, Uuid)> = sqlx::query_as(
        "SELECT id, worker_id FROM timesheets
         WHERE organization_id = ? AND pay_period_id = ? AND status = 'approved'",
    )
    .bind(org)
    .bind(period.id)
    .fetch_all(&mut *tx)
    .await
    .map_err(db_err)?;
    let mut approved_now: Vec<Uuid> = approved_now
        .into_iter()
        .filter(|(_, w)| worker_ids.contains(w))
        .map(|(sheet, _)| sheet)
        .collect();
    approved_now.sort();
    if approved_now != timesheet_ids {
        return Err(Error::Conflict(
            "time was approved or changed since the pay run was built: build it again".into(),
        ));
    }

    if !timesheet_ids.is_empty() {
        timesheets::lock_in_tx(&mut tx, actor, &timesheet_ids).await?;
    }
    pay_inputs::mark_included_in_tx(&mut tx, org, &input_ids, id).await?;
    pay_periods::set_period_status(&mut tx, period.id, PeriodStatus::Closed).await?;
    for c in fresh
        .iter()
        .filter(|c| c.worker_type == WorkerType::Employee)
    {
        time_off::accrue_for_period_in_tx(&mut tx, actor, c.worker_id, period.end_date, c.worked)
            .await?;
    }
    let changed = sqlx::query(
        "UPDATE pay_runs SET status = 'locked', locked_by = ?, locked_at = ?, updated_at = ?
         WHERE organization_id = ? AND id = ? AND status = 'review'",
    )
    .bind(actor.user_id)
    .bind(t)
    .bind(t)
    .bind(org)
    .bind(id)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?
    .rows_affected();
    if changed != 1 {
        return Err(Error::Conflict(
            "the pay run changed; reload it and try again".into(),
        ));
    }
    emit(
        &mut tx,
        org,
        "payrun.locked",
        json!({
            "pay_run_id": id,
            "pay_period_id": period.id,
            "legal_employer_id": before.legal_employer_id,
            "gross_total_cents": after.gross_total.0,
            "worker_count": after.worker_count,
        }),
    )
    .await?;

    let body = format!(
        "Your pay for {} is ready to view.",
        hrms_core::pay_runs::period_label(period.start_date, period.end_date)
    );
    for worker in &worker_ids {
        let users: Vec<Uuid> = sqlx::query_scalar(
            "SELECT id FROM users WHERE organization_id = ? AND worker_id = ? AND active = 1",
        )
        .bind(org)
        .bind(worker)
        .fetch_all(&mut *tx)
        .await
        .map_err(db_err)?;
        for user in users {
            notifications::notify(
                &mut tx,
                NewNotification {
                    organization_id: org,
                    user_id: Some(user),
                    email_to: None,
                    kind: "pay_summary_ready".into(),
                    title: "Pay summary ready".into(),
                    body: body.clone(),
                    link: Some("/me/pay".into()),
                },
            )
            .await?;
        }
    }

    audit::record(&mut tx, actor, "lock", RUN, id, Some(&before), Some(&after)).await?;
    tx.commit().await.map_err(db_err)?;
    Ok(after)
}

/// Marks a locked run exported (WP-406). Runs inside the caller's transaction, which audits the export.
pub async fn mark_exported_in_tx(tx: &mut Tx, organization_id: Uuid, id: Uuid) -> Result<()> {
    let changed = sqlx::query(
        "UPDATE pay_runs SET status = 'exported', updated_at = ?
         WHERE organization_id = ? AND id = ? AND status IN ('locked', 'exported')",
    )
    .bind(now())
    .bind(organization_id)
    .bind(id)
    .execute(&mut **tx)
    .await
    .map_err(db_err)?
    .rows_affected();
    if changed != 1 {
        return Err(Error::Conflict(
            "only a locked pay run can be exported".into(),
        ));
    }
    Ok(())
}

// ---------- reads ----------

/// Pay runs with optional filters, oldest first. Needs `PayRead`.
pub async fn list(store: &Store, actor: &Actor, filter: PayRunFilter) -> Result<Vec<PayRun>> {
    actor.require(Permission::PayRead)?;
    let status = filter.status.map(|s| s.as_str());
    let rows: Vec<RunRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {RUN_COLS} FROM pay_runs
         WHERE organization_id = ? AND (? IS NULL OR pay_period_id = ?) AND (? IS NULL OR status = ?)
         ORDER BY created_at, id"
    )))
    .bind(actor.organization_id)
    .bind(filter.pay_period_id)
    .bind(filter.pay_period_id)
    .bind(status)
    .bind(status)
    .fetch_all(&store.pool)
    .await
    .map_err(db_err)?;
    rows.into_iter().map(PayRun::try_from).collect()
}

/// One run with every worker's totals. Needs `PayRead`.
pub async fn get(store: &Store, actor: &Actor, id: Uuid) -> Result<PayRunDetail> {
    actor.require(Permission::PayRead)?;
    let org = actor.organization_id;
    let run = load_run(store, org, id).await?;
    let rows: Vec<WorkerRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {WORKER_COLS} FROM pay_run_workers WHERE organization_id = ? AND pay_run_id = ?
         ORDER BY worker_id"
    )))
    .bind(org)
    .bind(id)
    .fetch_all(&store.pool)
    .await
    .map_err(db_err)?;
    Ok(PayRunDetail {
        run,
        workers: rows.iter().map(worker_total).collect::<Result<_>>()?,
    })
}

/// One worker's pay in one run. `PayRead` sees everything. A worker sees their own pay once the run is locked, without
/// warnings. Anyone else gets Forbidden; a worker before lock gets NotFound.
pub async fn worker_detail(
    store: &Store,
    actor: &Actor,
    run_id: Uuid,
    worker_id: Uuid,
) -> Result<WorkerDetail> {
    let org = actor.organization_id;
    let run = load_run(store, org, run_id).await?;
    let can_read = actor.has(Permission::PayRead);
    if !can_read {
        if !actor.is_self(worker_id) {
            actor.require(Permission::PayRead)?;
        }
        if !is_locked(run.status) {
            return Err(Error::NotFound(WORKER));
        }
    }
    let row: WorkerRow = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {WORKER_COLS} FROM pay_run_workers
         WHERE organization_id = ? AND pay_run_id = ? AND worker_id = ?"
    )))
    .bind(org)
    .bind(run_id)
    .bind(worker_id)
    .fetch_optional(&store.pool)
    .await
    .map_err(db_err)?
    .ok_or(Error::NotFound(WORKER))?;
    let total = worker_total(&row)?;
    let lines = load_lines(store, org, run_id, worker_id).await?;
    Ok(WorkerDetail {
        pay_run_id: run_id,
        worker_id,
        worker_type: total.worker_type,
        gross: total.gross,
        worked_minutes: total.worked_minutes,
        lines,
        weeks: serde_json::from_str(&row.weeks).map_err(Error::internal)?,
        warnings: if can_read { total.warnings } else { Vec::new() },
    })
}

async fn load_lines(store: &Store, org: Uuid, run: Uuid, worker: Uuid) -> Result<Vec<PayRunLine>> {
    let rows: Vec<LineRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {LINE_COLS} FROM pay_run_lines
         WHERE organization_id = ? AND pay_run_id = ? AND worker_id = ? ORDER BY position"
    )))
    .bind(org)
    .bind(run)
    .bind(worker)
    .fetch_all(&store.pool)
    .await
    .map_err(db_err)?;
    rows.into_iter().map(PayRunLine::try_from).collect()
}

/// The signed-in worker's locked runs, newest period first (`GET /me/pay`). Empty for an actor with no worker.
pub async fn me_pay(store: &Store, actor: &Actor) -> Result<Vec<MyPayRun>> {
    let Some(worker_id) = actor.worker_id else {
        return Ok(Vec::new());
    };
    let org = actor.organization_id;
    let runs: Vec<(Uuid, String, Uuid, NaiveDate, NaiveDate, NaiveDate, i64)> = sqlx::query_as(
        "SELECT r.id, r.status, r.pay_period_id, p.start_date, p.end_date, p.pay_date, pw.gross_cents
         FROM pay_run_workers pw
         JOIN pay_runs r ON r.id = pw.pay_run_id AND r.organization_id = pw.organization_id
         JOIN pay_periods p ON p.id = r.pay_period_id
         WHERE pw.organization_id = ? AND pw.worker_id = ? AND r.status IN ('locked', 'exported')
         ORDER BY p.end_date DESC, r.id",
    )
    .bind(org)
    .bind(worker_id)
    .fetch_all(&store.pool)
    .await
    .map_err(db_err)?;
    let mut out = Vec::with_capacity(runs.len());
    for (run_id, status, period_id, start, end, pay_date, gross) in runs {
        out.push(MyPayRun {
            pay_run_id: run_id,
            pay_period_id: period_id,
            start_date: start,
            end_date: end,
            pay_date,
            status: PayRunStatus::parse(&status)
                .ok_or_else(|| Error::internal(format!("unknown pay run status {status}")))?,
            gross: Cents(gross),
            lines: load_lines(store, org, run_id, worker_id).await?,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agreements::create_agreement;
    use crate::organization::{create_legal_employer, create_work_location};
    use crate::pay_periods::create_pay_schedule;
    use crate::roles::create_job_role;
    use crate::testing::{actor_with, setup};
    use crate::time_entries::create_entry;
    use crate::users::{NewUser, authenticate, create_token, create_user};
    use crate::work_logs;
    use crate::workers::create_worker;
    use chrono::TimeZone;
    use hrms_core::agreements::{NewAgreement, PayBasis};
    use hrms_core::auth::{AccessRole, ActorType};
    use hrms_core::organization::{Address, NewLegalEmployer, NewWorkLocation};
    use hrms_core::pay_periods::{Frequency, NewPaySchedule};
    use hrms_core::roles::{Eeo1Category, NewJobRole, PayBasis as RolePayBasis, WorkerEligibility};
    use hrms_core::time_entries::NewTimeEntry;
    use hrms_core::workers::{ContractorEntity, NewWorker, WorkerStatus};

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    fn utc(y: i32, m: u32, day: u32, h: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(y, m, day, h, 0, 0).unwrap()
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

    fn hourly(role: Option<Uuid>, cents: i64) -> hrms_core::agreements::PayLineInput {
        hrms_core::agreements::PayLineInput {
            role_id: role,
            basis: PayBasis::Hourly,
            amount: Cents(cents),
            unit_label: None,
            commission_bps: None,
            commission_base: None,
            draw: None,
            overtime_eligible: true,
            description: None,
        }
    }

    /// Everything a pay run test needs: an employer, a semi-monthly schedule, a role, an employee with an hourly
    /// agreement and a signed-in person linked to them, a contractor, and the owner.
    struct Fx {
        store: Store,
        owner: Actor,
        employer: Uuid,
        schedule: Uuid,
        role: Uuid,
        employee: Uuid,
        employee_actor: Actor,
        contractor: Uuid,
    }

    async fn make_worker(
        store: &Store,
        owner: &Actor,
        employer: Uuid,
        location: Uuid,
        first: &str,
        worker_type: WorkerType,
    ) -> Uuid {
        create_worker(
            store,
            owner,
            NewWorker {
                legal_first_name: first.into(),
                legal_middle_name: None,
                legal_last_name: "Lovelace".into(),
                preferred_name: None,
                email: None,
                phone: None,
                address: None,
                custom_fields: Default::default(),
                worker_type,
                status: WorkerStatus::Candidate,
                legal_employer_id: employer,
                home_location_id: Some(location),
                department_id: None,
                manager_id: None,
                flsa_status: match worker_type {
                    WorkerType::Employee => Some(FlsaStatus::NonExempt),
                    WorkerType::Contractor => None,
                },
                contractor_entity: match worker_type {
                    WorkerType::Employee => None,
                    WorkerType::Contractor => Some(ContractorEntity::Individual),
                },
                business_name: None,
                start_date: None,
                end_date: None,
            },
        )
        .await
        .unwrap()
        .id
    }

    async fn linked_actor(store: &Store, owner: &Actor, worker: Uuid) -> Actor {
        let u = create_user(
            store,
            owner,
            NewUser {
                email: format!("{}@test.dev", new_id()),
                display_name: "Worker".into(),
                password: None,
                roles: vec![AccessRole::Employee],
                worker_id: Some(worker),
            },
        )
        .await
        .unwrap();
        let t = create_token(store, owner, u.id, "test", ActorType::User)
            .await
            .unwrap();
        authenticate(store, &t).await.unwrap()
    }

    async fn fixture() -> Fx {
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
        .unwrap()
        .id;
        let location = create_work_location(
            &store,
            &owner,
            NewWorkLocation {
                legal_employer_id: employer,
                name: "HQ".into(),
                address: addr(),
                time_zone: "America/New_York".into(),
            },
        )
        .await
        .unwrap()
        .id;
        let role = create_job_role(
            &store,
            &owner,
            NewJobRole {
                name: "Second Shooter".into(),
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
        .id;
        let employee = make_worker(
            &store,
            &owner,
            employer,
            location,
            "Ada",
            WorkerType::Employee,
        )
        .await;
        let contractor = make_worker(
            &store,
            &owner,
            employer,
            location,
            "Grace",
            WorkerType::Contractor,
        )
        .await;
        create_agreement(
            &store,
            &owner,
            employee,
            NewAgreement {
                effective_date: d(2026, 1, 1),
                lines: vec![hourly(Some(role), 2500)],
                notes: None,
            },
        )
        .await
        .unwrap();
        create_agreement(
            &store,
            &owner,
            contractor,
            NewAgreement {
                effective_date: d(2026, 1, 1),
                lines: vec![hrms_core::agreements::PayLineInput {
                    role_id: None,
                    basis: PayBasis::PerUnit,
                    amount: Cents(50),
                    unit_label: Some("photo".into()),
                    commission_bps: None,
                    commission_base: None,
                    draw: None,
                    overtime_eligible: false,
                    description: None,
                }],
                notes: None,
            },
        )
        .await
        .unwrap();
        let schedule = create_pay_schedule(
            &store,
            &owner,
            NewPaySchedule {
                legal_employer_id: employer,
                name: "Semi-monthly".into(),
                frequency: Frequency::SemiMonthly,
                anchor_start: d(2026, 1, 1),
                pay_day_offset_days: 5,
            },
        )
        .await
        .unwrap()
        .id;
        let employee_actor = linked_actor(&store, &owner, employee).await;
        Fx {
            store,
            owner,
            employer,
            schedule,
            role,
            employee,
            employee_actor,
            contractor,
        }
    }

    /// A closed manual entry for the employee in UTC hours from `from` to `to` on one day.
    async fn entry(f: &Fx, from: DateTime<Utc>, to: DateTime<Utc>) {
        create_entry(
            &f.store,
            &f.owner,
            NewTimeEntry {
                worker_id: f.employee,
                role_id: f.role,
                location_id: None,
                shift_id: None,
                clock_in: from,
                clock_out: to,
                breaks: vec![],
                notes: None,
                reason: "Phone clock was dead".into(),
            },
        )
        .await
        .unwrap();
    }

    /// Approves the employee's timesheet for the period containing `on`. Returns the period.
    async fn approve_period(f: &Fx, on: NaiveDate) -> PayPeriod {
        let p = pay_periods::period_for(&f.store, &f.owner, f.schedule, on)
            .await
            .unwrap();
        let sheet = timesheets::get_or_create(&f.store, &f.owner, f.employee, p.id)
            .await
            .unwrap();
        timesheets::submit(&f.store, &f.employee_actor, sheet.timesheet.id)
            .await
            .unwrap();
        timesheets::approve(&f.store, &f.owner, sheet.timesheet.id)
            .await
            .unwrap();
        p
    }

    #[tokio::test]
    async fn create_one_run_per_period_and_employer() {
        let f = fixture().await;
        let p = approve_period(&f, d(2026, 3, 5)).await;
        let run = create(
            &f.store,
            &f.owner,
            NewPayRun {
                pay_period_id: p.id,
                notes: Some("  March first half  ".into()),
            },
        )
        .await
        .unwrap();
        assert_eq!(run.status, PayRunStatus::Draft);
        assert_eq!(run.legal_employer_id, f.employer);
        assert_eq!(run.notes.as_deref(), Some("March first half"));

        let again = create(
            &f.store,
            &f.owner,
            NewPayRun {
                pay_period_id: p.id,
                notes: None,
            },
        )
        .await;
        assert!(matches!(again, Err(Error::Conflict(_))));

        let listed = list(
            &f.store,
            &f.owner,
            PayRunFilter {
                pay_period_id: Some(p.id),
                status: Some(PayRunStatus::Draft),
            },
        )
        .await
        .unwrap();
        assert_eq!(listed.len(), 1);
    }

    #[tokio::test]
    async fn create_needs_pay_manage_and_a_real_period() {
        let f = fixture().await;
        let accountant = actor_with(&f.store, &f.owner, &[AccessRole::Accountant]).await;
        let p = approve_period(&f, d(2026, 3, 5)).await;
        let denied = create(
            &f.store,
            &accountant,
            NewPayRun {
                pay_period_id: p.id,
                notes: None,
            },
        )
        .await;
        assert!(matches!(denied, Err(Error::Forbidden(_))));
        let missing = create(
            &f.store,
            &f.owner,
            NewPayRun {
                pay_period_id: new_id(),
                notes: None,
            },
        )
        .await;
        assert!(matches!(missing, Err(Error::NotFound(_))));
    }

    #[tokio::test]
    async fn build_pays_hourly_overtime_and_contractor_units() {
        let f = fixture().await;
        // Mon 2026-03-02 to Fri 2026-03-06: 5 x 10h = 50h, so 10h overtime at $25.00 (the premium is ½ × $25 × 10).
        for day in 2..=6 {
            entry(&f, utc(2026, 3, day, 13), utc(2026, 3, day, 23)).await;
        }
        let p = approve_period(&f, d(2026, 3, 5)).await;
        // The contractor delivered 120 photos at $0.50 in the same period, approved.
        let log = work_logs::submit_work_log(
            &f.store,
            &f.owner,
            hrms_core::work_logs::NewWorkLog {
                worker_id: f.contractor,
                work_date: d(2026, 3, 4),
                role_id: None,
                shift_id: None,
                event_id: None,
                description: "Edits".into(),
                quantity: Some(120),
                minutes: None,
                amount: None,
            },
        )
        .await
        .unwrap();
        work_logs::approve_work_log(
            &f.store,
            &f.owner,
            log.id,
            hrms_core::work_logs::WorkLogDecision { note: None },
        )
        .await
        .unwrap();
        let run = create(
            &f.store,
            &f.owner,
            NewPayRun {
                pay_period_id: p.id,
                notes: None,
            },
        )
        .await
        .unwrap();
        let detail = build(&f.store, &f.owner, run.id).await.unwrap();
        assert_eq!(detail.run.status, PayRunStatus::Review);

        let emp = worker_detail(&f.store, &f.owner, run.id, f.employee)
            .await
            .unwrap();
        // 40h regular at $25.00 = $1,000.00; 10h overtime premium = $125.00 (the straight time already covers 10h).
        let regular: i64 = emp
            .lines
            .iter()
            .filter(|l| l.line.earning == EarningType::Regular)
            .map(|l| l.line.amount.0)
            .sum();
        let overtime: i64 = emp
            .lines
            .iter()
            .filter(|l| l.line.earning == EarningType::Overtime)
            .map(|l| l.line.amount.0)
            .sum();
        assert_eq!(regular, 125_000);
        assert_eq!(overtime, 12_500);
        assert_eq!(emp.gross, Cents(137_500));
        assert_eq!(emp.worked_minutes, Minutes(3000));

        let con = worker_detail(&f.store, &f.owner, run.id, f.contractor)
            .await
            .unwrap();
        assert_eq!(con.gross, Cents(6_000));
        assert_eq!(con.lines[0].line.earning, EarningType::PerUnit);

        assert_eq!(detail.run.worker_count, 2);
        assert_eq!(detail.run.gross_total, Cents(143_500));
        let fetched = get(&f.store, &f.owner, run.id).await.unwrap();
        assert_eq!(fetched.workers.len(), 2);
    }

    #[tokio::test]
    async fn missing_timesheet_is_a_warning_not_a_failure() {
        let f = fixture().await;
        entry(&f, utc(2026, 3, 3, 13), utc(2026, 3, 3, 21)).await;
        let p = pay_periods::period_for(&f.store, &f.owner, f.schedule, d(2026, 3, 5))
            .await
            .unwrap();
        let run = create(
            &f.store,
            &f.owner,
            NewPayRun {
                pay_period_id: p.id,
                notes: None,
            },
        )
        .await
        .unwrap();
        let detail = build(&f.store, &f.owner, run.id).await.unwrap();
        let emp = detail
            .workers
            .iter()
            .find(|w| w.worker_id == f.employee)
            .unwrap();
        assert_eq!(emp.gross, Cents(0));
        assert!(
            emp.warnings
                .iter()
                .any(|w| w.contains("no approved timesheet"))
        );
        // The unapproved time blocks the lock: its entries would otherwise go unpaid.
        let locked = lock(&f.store, &f.owner, run.id).await;
        assert!(matches!(locked, Err(Error::Conflict(_))));
    }

    #[tokio::test]
    async fn lock_closes_the_period_and_locks_time_and_inputs() {
        let f = fixture().await;
        entry(&f, utc(2026, 3, 3, 13), utc(2026, 3, 3, 21)).await;
        let p = approve_period(&f, d(2026, 3, 5)).await;
        let bonus = pay_inputs::create_pay_input(
            &f.store,
            &f.owner,
            hrms_core::pay_inputs::NewPayInput {
                worker_id: f.employee,
                date: d(2026, 3, 3),
                kind: hrms_core::pay_inputs::InputKind::Bonus {
                    discretionary: false,
                },
                amount: Some(Cents(5_000)),
                note: None,
            },
        )
        .await
        .unwrap();
        pay_inputs::approve_pay_input(&f.store, &f.owner, bonus.id)
            .await
            .unwrap();
        let run = create(
            &f.store,
            &f.owner,
            NewPayRun {
                pay_period_id: p.id,
                notes: None,
            },
        )
        .await
        .unwrap();
        build(&f.store, &f.owner, run.id).await.unwrap();

        // Building on review again is fine; lock needs review.
        let locked = lock(&f.store, &f.owner, run.id).await.unwrap();
        assert_eq!(locked.status, PayRunStatus::Locked);
        assert_eq!(locked.locked_by, Some(f.owner.user_id));

        let period = load_period(&f.store, f.owner.organization_id, p.id)
            .await
            .unwrap();
        assert_eq!(period.status, PeriodStatus::Closed);

        let sheet = timesheets::get_or_create(&f.store, &f.owner, f.employee, p.id)
            .await
            .unwrap();
        assert_eq!(
            sheet.timesheet.status,
            hrms_core::timesheets::TimesheetStatus::Locked
        );

        let inputs = pay_inputs::list_pay_inputs(
            &f.store,
            &f.owner,
            &hrms_core::pay_inputs::PayInputFilter {
                worker_id: Some(f.employee),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(
            inputs[0].status,
            hrms_core::pay_inputs::InputStatus::Included
        );
        assert_eq!(inputs[0].pay_run_id, Some(run.id));

        // Lock is not repeatable, and a locked run cannot be built again.
        assert!(matches!(
            lock(&f.store, &f.owner, run.id).await,
            Err(Error::Conflict(_))
        ));
        assert!(matches!(
            build(&f.store, &f.owner, run.id).await,
            Err(Error::Conflict(_))
        ));
    }

    #[tokio::test]
    async fn lock_refuses_a_stale_run() {
        let f = fixture().await;
        entry(&f, utc(2026, 3, 3, 13), utc(2026, 3, 3, 21)).await;
        let p = approve_period(&f, d(2026, 3, 5)).await;
        let run = create(
            &f.store,
            &f.owner,
            NewPayRun {
                pay_period_id: p.id,
                notes: None,
            },
        )
        .await
        .unwrap();
        build(&f.store, &f.owner, run.id).await.unwrap();
        // A new time entry approved after the build changes the numbers.
        entry(&f, utc(2026, 3, 4, 13), utc(2026, 3, 4, 17)).await;
        let sheet = timesheets::get_or_create(&f.store, &f.owner, f.employee, p.id)
            .await
            .unwrap();
        // The timesheet is already approved, so the new entry must be reviewed by a rebuild: lock refuses.
        let _ = sheet;
        let locked = lock(&f.store, &f.owner, run.id).await;
        assert!(matches!(locked, Err(Error::Conflict(_))));
        // Rebuilding picks the new entry up and locks cleanly.
        build(&f.store, &f.owner, run.id).await.unwrap();
        assert!(lock(&f.store, &f.owner, run.id).await.is_ok());
    }

    #[tokio::test]
    async fn worker_sees_own_pay_only_after_lock() {
        let f = fixture().await;
        entry(&f, utc(2026, 3, 3, 13), utc(2026, 3, 3, 21)).await;
        let p = approve_period(&f, d(2026, 3, 5)).await;
        let run = create(
            &f.store,
            &f.owner,
            NewPayRun {
                pay_period_id: p.id,
                notes: None,
            },
        )
        .await
        .unwrap();
        build(&f.store, &f.owner, run.id).await.unwrap();

        let before = worker_detail(&f.store, &f.employee_actor, run.id, f.employee).await;
        assert!(matches!(before, Err(Error::NotFound(_))));
        let other = worker_detail(&f.store, &f.employee_actor, run.id, f.contractor).await;
        assert!(matches!(other, Err(Error::Forbidden(_))));
        assert!(
            me_pay(&f.store, &f.employee_actor)
                .await
                .unwrap()
                .is_empty()
        );

        lock(&f.store, &f.owner, run.id).await.unwrap();
        let mine = worker_detail(&f.store, &f.employee_actor, run.id, f.employee)
            .await
            .unwrap();
        assert_eq!(mine.gross, Cents(8 * 2500));
        assert!(mine.warnings.is_empty());
        let other = worker_detail(&f.store, &f.employee_actor, run.id, f.contractor).await;
        assert!(matches!(other, Err(Error::Forbidden(_))));

        let pay = me_pay(&f.store, &f.employee_actor).await.unwrap();
        assert_eq!(pay.len(), 1);
        assert_eq!(pay[0].gross, Cents(8 * 2500));
        assert_eq!(pay[0].status, PayRunStatus::Locked);
    }

    #[tokio::test]
    async fn retro_pays_a_back_dated_rate_increase_once() {
        let f = fixture().await;
        // Period 1 (Mar 1–15): 8h at $25.00, locked.
        entry(&f, utc(2026, 3, 3, 13), utc(2026, 3, 3, 21)).await;
        let p1 = approve_period(&f, d(2026, 3, 5)).await;
        let run1 = create(
            &f.store,
            &f.owner,
            NewPayRun {
                pay_period_id: p1.id,
                notes: None,
            },
        )
        .await
        .unwrap();
        build(&f.store, &f.owner, run1.id).await.unwrap();
        lock(&f.store, &f.owner, run1.id).await.unwrap();

        // A back-dated version: $30.00 from Mar 1, after period 1 was paid.
        create_agreement(
            &f.store,
            &f.owner,
            f.employee,
            NewAgreement {
                effective_date: d(2026, 3, 1),
                lines: vec![hourly(Some(f.role), 3000)],
                notes: None,
            },
        )
        .await
        .unwrap();

        // Period 2 (Mar 16–31): one 4h shift at the new rate.
        entry(&f, utc(2026, 3, 17, 13), utc(2026, 3, 17, 17)).await;
        let p2 = approve_period(&f, d(2026, 3, 20)).await;
        let run2 = create(
            &f.store,
            &f.owner,
            NewPayRun {
                pay_period_id: p2.id,
                notes: None,
            },
        )
        .await
        .unwrap();
        let detail = build(&f.store, &f.owner, run2.id).await.unwrap();
        let emp = worker_detail(&f.store, &f.owner, run2.id, f.employee)
            .await
            .unwrap();
        let retro: Vec<&PayRunLine> = emp
            .lines
            .iter()
            .filter(|l| l.line.earning == EarningType::Retro)
            .collect();
        assert_eq!(retro.len(), 1);
        // 8h × ($30.00 − $25.00) = $40.00.
        assert_eq!(retro[0].line.amount, Cents(4_000));
        assert_eq!(retro[0].for_period_id, Some(p1.id));
        assert_eq!(
            retro[0].line.explanation,
            "Rate change effective 2026-03-01: +$40.00 for period Mar 1–15"
        );
        assert_eq!(
            detail
                .workers
                .iter()
                .find(|w| w.worker_id == f.employee)
                .unwrap()
                .gross,
            Cents(4_000 + 4 * 3000)
        );

        lock(&f.store, &f.owner, run2.id).await.unwrap();

        // Period 3 (Apr 1–15): one 4h shift. Periods 1 and 2 now recalculate to what they paid (the retro for period 1
        // is already paid), so period 3 carries no retro line.
        entry(&f, utc(2026, 4, 2, 13), utc(2026, 4, 2, 17)).await;
        let p3 = approve_period(&f, d(2026, 4, 2)).await;
        let run3 = create(
            &f.store,
            &f.owner,
            NewPayRun {
                pay_period_id: p3.id,
                notes: None,
            },
        )
        .await
        .unwrap();
        build(&f.store, &f.owner, run3.id).await.unwrap();
        let again = worker_detail(&f.store, &f.owner, run3.id, f.employee)
            .await
            .unwrap();
        assert!(
            again
                .lines
                .iter()
                .all(|l| l.line.earning != EarningType::Retro)
        );
        assert_eq!(again.gross, Cents(4 * 3000));
    }

    #[tokio::test]
    async fn retro_reduction_is_a_warning_not_a_negative_line() {
        let f = fixture().await;
        entry(&f, utc(2026, 3, 3, 13), utc(2026, 3, 3, 21)).await;
        let p1 = approve_period(&f, d(2026, 3, 5)).await;
        let run1 = create(
            &f.store,
            &f.owner,
            NewPayRun {
                pay_period_id: p1.id,
                notes: None,
            },
        )
        .await
        .unwrap();
        build(&f.store, &f.owner, run1.id).await.unwrap();
        lock(&f.store, &f.owner, run1.id).await.unwrap();

        // A back-dated $20.00 version lowers period 1.
        create_agreement(
            &f.store,
            &f.owner,
            f.employee,
            NewAgreement {
                effective_date: d(2026, 3, 1),
                lines: vec![hourly(Some(f.role), 2000)],
                notes: None,
            },
        )
        .await
        .unwrap();
        entry(&f, utc(2026, 3, 17, 13), utc(2026, 3, 17, 17)).await;
        let p2 = approve_period(&f, d(2026, 3, 20)).await;
        let run2 = create(
            &f.store,
            &f.owner,
            NewPayRun {
                pay_period_id: p2.id,
                notes: None,
            },
        )
        .await
        .unwrap();
        let detail = build(&f.store, &f.owner, run2.id).await.unwrap();
        let emp = worker_detail(&f.store, &f.owner, run2.id, f.employee)
            .await
            .unwrap();
        assert!(
            emp.lines
                .iter()
                .all(|l| l.line.earning != EarningType::Retro)
        );
        let warnings = &detail
            .workers
            .iter()
            .find(|w| w.worker_id == f.employee)
            .unwrap()
            .warnings;
        assert!(warnings.iter().any(|w| w.contains("lower than was paid")));
    }

    #[tokio::test]
    async fn build_needs_pay_manage_and_mark_exported_needs_locked() {
        let f = fixture().await;
        let p = approve_period(&f, d(2026, 3, 5)).await;
        let run = create(
            &f.store,
            &f.owner,
            NewPayRun {
                pay_period_id: p.id,
                notes: None,
            },
        )
        .await
        .unwrap();
        let hr = actor_with(&f.store, &f.owner, &[AccessRole::HrAdmin]).await;
        assert!(matches!(
            build(&f.store, &hr, run.id).await,
            Err(Error::Forbidden(_))
        ));
        assert!(get(&f.store, &hr, run.id).await.is_ok());
        let mut tx = f.store.begin().await.unwrap();
        assert!(matches!(
            mark_exported_in_tx(&mut tx, f.owner.organization_id, run.id).await,
            Err(Error::Conflict(_))
        ));
        tx.rollback().await.unwrap();
    }

    #[tokio::test]
    async fn other_orgs_cannot_see_runs() {
        let f = fixture().await;
        let p = approve_period(&f, d(2026, 3, 5)).await;
        let run = create(
            &f.store,
            &f.owner,
            NewPayRun {
                pay_period_id: p.id,
                notes: None,
            },
        )
        .await
        .unwrap();
        let (other_store, other_owner) = {
            // A second organization in the same store.
            let b = crate::testing::bootstrap(&f.store).await;
            (
                f.store.clone(),
                authenticate(&f.store, &b.token).await.unwrap(),
            )
        };
        assert!(matches!(
            get(&other_store, &other_owner, run.id).await,
            Err(Error::NotFound(_))
        ));
        assert!(matches!(
            build(&other_store, &other_owner, run.id).await,
            Err(Error::NotFound(_))
        ));
    }

    #[tokio::test]
    async fn period_without_time_builds_to_zero() {
        // No timesheet, no time, no inputs: the run builds with no lines and no gross.
        let f = fixture().await;
        let p = approve_period(&f, d(2026, 3, 5)).await;
        let run = create(
            &f.store,
            &f.owner,
            NewPayRun {
                pay_period_id: p.id,
                notes: None,
            },
        )
        .await
        .unwrap();
        let detail = build(&f.store, &f.owner, run.id).await.unwrap();
        assert_eq!(detail.run.gross_total, Cents(0));
    }
}
