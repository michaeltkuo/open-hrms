//! Export profiles and the pay-entry worksheet (WP-406, PRL-4). Pure rules and rendering live in `hrms_core::exports`.
//!
//! Permissions: profiles (list, read, create, update) and the CSV export need `PayManage`; the worksheet needs
//! `PayRead`. An export needs a locked run. In one transaction it marks the run exported (`mark_exported_in_tx`, which
//! does not audit) and writes the audit row for the export itself. Built-in profiles are read-only.
use chrono::{DateTime, NaiveDate, Utc};
use hrms_core::auth::{Actor, Permission};
use hrms_core::exports::*;
use hrms_core::ids::new_id;
use hrms_core::money::Cents;
use hrms_core::pay_calc::{EarningType, PayLineOut};
use hrms_core::pay_runs::PayRunStatus;
use hrms_core::time::Minutes;
use hrms_core::workers::WorkerType;
use hrms_core::{Error, Result};
use uuid::Uuid;

use crate::Store;
use crate::audit;
use crate::db::{db_err, now};
use crate::pay_runs::mark_exported_in_tx;

const PROFILE: &str = "export_profile";
const RUN: &str = "pay_run";
const CSV_TYPE: &str = "text/csv; charset=utf-8";

const PROFILE_COLS: &str = "id, organization_id, name, columns, granularity, earning_codes, include_contractors, date_format, created_at, updated_at";

#[derive(sqlx::FromRow)]
struct ProfileRow {
    id: Uuid,
    organization_id: Uuid,
    name: String,
    columns: String,
    granularity: String,
    earning_codes: String,
    include_contractors: bool,
    date_format: String,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl TryFrom<ProfileRow> for ExportProfile {
    type Error = Error;
    fn try_from(r: ProfileRow) -> Result<Self> {
        Ok(ExportProfile {
            id: r.id,
            organization_id: r.organization_id,
            name: r.name,
            columns: serde_json::from_str(&r.columns).map_err(Error::internal)?,
            granularity: Granularity::parse(&r.granularity).ok_or_else(|| {
                Error::internal(format!("unknown export granularity {}", r.granularity))
            })?,
            earning_codes: serde_json::from_str(&r.earning_codes).map_err(Error::internal)?,
            include_contractors: r.include_contractors,
            date_format: r.date_format,
            builtin: false,
            created_at: r.created_at,
            updated_at: r.updated_at,
        })
    }
}

/// Loads a profile: a built-in one by its fixed id, otherwise one of the organization's own.
async fn load_profile(store: &Store, org: Uuid, id: Uuid) -> Result<ExportProfile> {
    if let Some(b) = builtin_profiles().into_iter().find(|p| p.id == id) {
        return Ok(b);
    }
    let row: ProfileRow = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {PROFILE_COLS} FROM export_profiles WHERE organization_id = ? AND id = ?"
    )))
    .bind(org)
    .bind(id)
    .fetch_optional(&store.pool)
    .await
    .map_err(db_err)?
    .ok_or(Error::NotFound(PROFILE))?;
    ExportProfile::try_from(row)
}

async fn insert_profile(tx: &mut crate::db::Tx, p: &ExportProfile) -> Result<()> {
    let columns = serde_json::to_string(&p.columns).map_err(Error::internal)?;
    let codes = serde_json::to_string(&p.earning_codes).map_err(Error::internal)?;
    sqlx::query(
        "INSERT INTO export_profiles (id, organization_id, name, columns, granularity, earning_codes,
            include_contractors, date_format, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(p.id)
    .bind(p.organization_id)
    .bind(&p.name)
    .bind(columns)
    .bind(p.granularity.as_str())
    .bind(codes)
    .bind(p.include_contractors)
    .bind(&p.date_format)
    .bind(p.created_at)
    .bind(p.updated_at)
    .execute(&mut **tx)
    .await
    .map_err(db_err)?;
    Ok(())
}

/// Every profile the organization can use: the built-in ones first, then its own by name. Needs `PayManage`.
pub async fn list_profiles(store: &Store, actor: &Actor) -> Result<Vec<ExportProfile>> {
    actor.require(Permission::PayManage)?;
    let rows: Vec<ProfileRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {PROFILE_COLS} FROM export_profiles WHERE organization_id = ? ORDER BY name, id"
    )))
    .bind(actor.organization_id)
    .fetch_all(&store.pool)
    .await
    .map_err(db_err)?;
    let mut out = builtin_profiles();
    for r in rows {
        out.push(ExportProfile::try_from(r)?);
    }
    Ok(out)
}

/// One profile by id. Needs `PayManage`.
pub async fn get_profile(store: &Store, actor: &Actor, id: Uuid) -> Result<ExportProfile> {
    actor.require(Permission::PayManage)?;
    load_profile(store, actor.organization_id, id).await
}

/// Creates an organization profile. Needs `PayManage`. Writes an audit entry in the same transaction.
pub async fn create_profile(
    store: &Store,
    actor: &Actor,
    input: NewExportProfile,
) -> Result<ExportProfile> {
    actor.require(Permission::PayManage)?;
    validate_new_profile(&input)?;
    let at = now();
    let profile = ExportProfile {
        id: new_id(),
        organization_id: actor.organization_id,
        name: input.name.trim().to_string(),
        columns: input.columns,
        granularity: input.granularity,
        earning_codes: input.earning_codes,
        include_contractors: input.include_contractors,
        date_format: input.date_format,
        builtin: false,
        created_at: at,
        updated_at: at,
    };
    let mut tx = store.begin().await?;
    insert_profile(&mut tx, &profile).await?;
    audit::record(
        &mut tx,
        actor,
        "create",
        PROFILE,
        profile.id,
        None::<&()>,
        Some(&profile),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(profile)
}

/// Changes an organization profile. Needs `PayManage`. Built-in profiles are read-only (Conflict).
pub async fn update_profile(
    store: &Store,
    actor: &Actor,
    id: Uuid,
    patch: UpdateExportProfile,
) -> Result<ExportProfile> {
    actor.require(Permission::PayManage)?;
    validate_update_profile(&patch)?;
    let before = load_profile(store, actor.organization_id, id).await?;
    if before.builtin {
        return Err(Error::Conflict(
            "built-in export profiles are read-only; copy one instead".into(),
        ));
    }
    let mut after = before.clone();
    if let Some(name) = patch.name {
        after.name = name.trim().to_string();
    }
    if let Some(columns) = patch.columns {
        after.columns = columns;
    }
    if let Some(granularity) = patch.granularity {
        after.granularity = granularity;
    }
    if let Some(codes) = patch.earning_codes {
        after.earning_codes = codes;
    }
    if let Some(include) = patch.include_contractors {
        after.include_contractors = include;
    }
    if let Some(fmt) = patch.date_format {
        after.date_format = fmt;
    }
    after.updated_at = now();

    let columns = serde_json::to_string(&after.columns).map_err(Error::internal)?;
    let codes = serde_json::to_string(&after.earning_codes).map_err(Error::internal)?;
    let mut tx = store.begin().await?;
    sqlx::query(
        "UPDATE export_profiles SET name = ?, columns = ?, granularity = ?, earning_codes = ?,
            include_contractors = ?, date_format = ?, updated_at = ?
         WHERE organization_id = ? AND id = ?",
    )
    .bind(&after.name)
    .bind(columns)
    .bind(after.granularity.as_str())
    .bind(codes)
    .bind(after.include_contractors)
    .bind(&after.date_format)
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
        PROFILE,
        id,
        Some(&before),
        Some(&after),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(after)
}

/// The header facts of one run: its status and its period's dates.
struct RunHeader {
    status: PayRunStatus,
    start: NaiveDate,
    end: NaiveDate,
    pay_date: NaiveDate,
}

async fn load_run_header(store: &Store, org: Uuid, run: Uuid) -> Result<RunHeader> {
    let (status, start, end, pay_date): (String, NaiveDate, NaiveDate, NaiveDate) = sqlx::query_as(
        "SELECT r.status, p.start_date, p.end_date, p.pay_date
             FROM pay_runs r
             JOIN pay_periods p ON p.id = r.pay_period_id AND p.organization_id = r.organization_id
             WHERE r.organization_id = ? AND r.id = ?",
    )
    .bind(org)
    .bind(run)
    .fetch_optional(&store.pool)
    .await
    .map_err(db_err)?
    .ok_or(Error::NotFound(RUN))?;
    Ok(RunHeader {
        status: PayRunStatus::parse(&status)
            .ok_or_else(|| Error::internal(format!("unknown pay run status {status}")))?,
        start,
        end,
        pay_date,
    })
}

/// One stored pay line joined to its worker, job role and period.
#[derive(sqlx::FromRow)]
struct LineSql {
    worker_id: Uuid,
    earning: String,
    role_id: Option<Uuid>,
    minutes: Option<i64>,
    quantity: Option<i64>,
    rate_cents: Option<i64>,
    amount_cents: i64,
    explanation: String,
    source_ids: String,
    legal_first_name: String,
    legal_last_name: String,
    worker_type: String,
    email: Option<String>,
    custom_fields: String,
    role_name: Option<String>,
    period_start: NaiveDate,
    period_end: NaiveDate,
    pay_date: NaiveDate,
}

/// The `payroll_id` custom field as text, when the worker has one.
fn payroll_id_of(custom_fields: &str) -> Result<Option<String>> {
    let map: serde_json::Map<String, serde_json::Value> =
        serde_json::from_str(custom_fields).map_err(Error::internal)?;
    Ok(match map.get("payroll_id") {
        Some(serde_json::Value::String(s)) if !s.trim().is_empty() => Some(s.trim().to_string()),
        Some(serde_json::Value::Number(n)) => Some(n.to_string()),
        _ => None,
    })
}

impl TryFrom<LineSql> for ExportRow {
    type Error = Error;
    fn try_from(r: LineSql) -> Result<Self> {
        let earning = serde_json::from_value::<EarningType>(serde_json::Value::String(r.earning))
            .map_err(Error::internal)?;
        Ok(ExportRow {
            worker_id: r.worker_id,
            display_name: format!("{} {}", r.legal_first_name, r.legal_last_name),
            worker_type: WorkerType::parse(&r.worker_type)
                .ok_or_else(|| Error::internal(format!("unknown worker type {}", r.worker_type)))?,
            payroll_id: payroll_id_of(&r.custom_fields)?,
            legal_first_name: r.legal_first_name,
            legal_last_name: r.legal_last_name,
            email: r.email,
            role_name: r.role_name,
            line: PayLineOut {
                earning,
                role_id: r.role_id,
                minutes: r.minutes.map(Minutes),
                quantity: r.quantity,
                rate: r.rate_cents.map(Cents),
                amount: Cents(r.amount_cents),
                explanation: r.explanation,
                source_ids: serde_json::from_str(&r.source_ids).map_err(Error::internal)?,
            },
            period_start: r.period_start,
            period_end: r.period_end,
            pay_date: r.pay_date,
        })
    }
}

/// Every line of a run, ordered by worker name then pay-line position.
async fn load_rows(store: &Store, org: Uuid, run: Uuid) -> Result<Vec<ExportRow>> {
    let rows: Vec<LineSql> = sqlx::query_as(
        "SELECT l.worker_id, l.earning, l.role_id, l.minutes, l.quantity, l.rate_cents,
                l.amount_cents, l.explanation, l.source_ids,
                w.legal_first_name, w.legal_last_name, w.worker_type, w.email, w.custom_fields,
                jr.name AS role_name,
                p.start_date AS period_start, p.end_date AS period_end, p.pay_date
         FROM pay_run_lines l
         JOIN pay_runs r ON r.id = l.pay_run_id AND r.organization_id = l.organization_id
         JOIN pay_periods p ON p.id = r.pay_period_id AND p.organization_id = r.organization_id
         JOIN workers w ON w.id = l.worker_id AND w.organization_id = l.organization_id
         LEFT JOIN job_roles jr ON jr.id = l.role_id AND jr.organization_id = l.organization_id
         WHERE l.organization_id = ? AND l.pay_run_id = ?
         ORDER BY w.legal_last_name, w.legal_first_name, w.id, l.position",
    )
    .bind(org)
    .bind(run)
    .fetch_all(&store.pool)
    .await
    .map_err(db_err)?;
    rows.into_iter().map(ExportRow::try_from).collect()
}

/// `pay-run-2026-11-01-patriot-pay-entry.csv`: the file name for an export.
fn file_name(start: NaiveDate, profile_name: &str) -> String {
    let mut slug = String::new();
    for c in profile_name.chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c.to_ascii_lowercase());
        } else if !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let slug = slug.trim_matches('-');
    let slug = if slug.is_empty() { "export" } else { slug };
    format!("pay-run-{}-{slug}.csv", start.format("%Y-%m-%d"))
}

/// Exports a locked run in a profile's layout. Returns `(filename, content type, bytes)`. Needs `PayManage`.
///
/// The run must be locked or already exported (Conflict otherwise); exporting again re-downloads the file. The run is marked exported and the
/// export audited in the same transaction. Workers with no pay lines in the run are not in the file.
pub async fn export_run(
    store: &Store,
    actor: &Actor,
    run_id: Uuid,
    profile_id: Uuid,
) -> Result<(String, String, Vec<u8>)> {
    actor.require(Permission::PayManage)?;
    let org = actor.organization_id;
    let profile = load_profile(store, org, profile_id).await?;
    let header = load_run_header(store, org, run_id).await?;
    if !matches!(header.status, PayRunStatus::Locked | PayRunStatus::Exported) {
        return Err(Error::Conflict(
            "only a locked pay run can be exported".into(),
        ));
    }
    let rows = load_rows(store, org, run_id).await?;
    let csv = render_csv(&profile, &rows);
    let filename = file_name(header.start, &profile.name);
    let line_count = csv.lines().count().saturating_sub(1);

    let mut tx = store.begin().await?;
    mark_exported_in_tx(&mut tx, org, run_id).await?;
    audit::record(
        &mut tx,
        actor,
        "export",
        RUN,
        run_id,
        None::<&()>,
        Some(&serde_json::json!({
            "profile_id": profile.id,
            "profile_name": profile.name,
            "filename": filename,
            "rows": line_count,
        })),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok((filename, CSV_TYPE.to_string(), csv.into_bytes()))
}

/// The printable pay-entry worksheet for a run, as HTML. Needs `PayRead`. Any run status can be printed; a run that is
/// not locked yet shows its current lines.
pub async fn worksheet(store: &Store, actor: &Actor, run_id: Uuid) -> Result<String> {
    actor.require(Permission::PayRead)?;
    let org = actor.organization_id;
    let header = load_run_header(store, org, run_id).await?;
    let rows = load_rows(store, org, run_id).await?;
    let title = run_title(header.start, header.end, header.pay_date);
    Ok(render_worksheet_html(&title, &rows))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    use crate::organization::create_legal_employer;
    use crate::pay_periods::{create_pay_schedule, period_for};
    use crate::testing::{actor_with, setup};
    use crate::workers::create_worker;
    use hrms_core::auth::AccessRole;
    use hrms_core::organization::{Address, NewLegalEmployer};
    use hrms_core::pay_periods::{Frequency, NewPaySchedule, PayPeriod};
    use hrms_core::workers::{ContractorEntity, FlsaStatus, NewWorker, WorkerStatus};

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

    fn profile_input(name: &str) -> NewExportProfile {
        NewExportProfile {
            name: name.into(),
            columns: vec![
                ColumnSpec {
                    column: Column::LegalLastName,
                    header: "Last".into(),
                },
                ColumnSpec {
                    column: Column::Hours,
                    header: "Hours".into(),
                },
                ColumnSpec {
                    column: Column::Amount,
                    header: "Amount".into(),
                },
            ],
            granularity: Granularity::LinePerEarning,
            earning_codes: BTreeMap::new(),
            include_contractors: false,
            date_format: DEFAULT_DATE_FORMAT.into(),
        }
    }

    /// An employer, a semi-monthly schedule and its November 1–15 period, and workers created through the service.
    struct Fx {
        store: Store,
        owner: Actor,
        employer: Uuid,
        period: PayPeriod,
        ada: Uuid,
        grace: Uuid,
    }

    async fn worker(
        store: &Store,
        owner: &Actor,
        employer: Uuid,
        first: &str,
        last: &str,
        kind: WorkerType,
    ) -> Uuid {
        create_worker(
            store,
            owner,
            NewWorker {
                legal_first_name: first.into(),
                legal_middle_name: None,
                legal_last_name: last.into(),
                preferred_name: None,
                email: Some(format!("{}@test.dev", new_id())),
                phone: None,
                address: None,
                custom_fields: Default::default(),
                worker_type: kind,
                status: WorkerStatus::Candidate,
                legal_employer_id: employer,
                home_location_id: None,
                department_id: None,
                manager_id: None,
                flsa_status: match kind {
                    WorkerType::Employee => Some(FlsaStatus::NonExempt),
                    WorkerType::Contractor => None,
                },
                contractor_entity: match kind {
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
        let period = period_for(&store, &owner, schedule, d(2026, 11, 5))
            .await
            .unwrap();
        let ada = worker(
            &store,
            &owner,
            employer,
            "Ada",
            "Lovelace",
            WorkerType::Employee,
        )
        .await;
        let grace = worker(
            &store,
            &owner,
            employer,
            "Grace",
            "Hopper",
            WorkerType::Employee,
        )
        .await;
        // A payroll id for Ada, set directly: the custom field definition is not what these tests exercise.
        sqlx::query("UPDATE workers SET custom_fields = ? WHERE id = ?")
            .bind(r#"{"payroll_id":"P-7"}"#)
            .bind(ada)
            .execute(&store.pool)
            .await
            .unwrap();
        Fx {
            store,
            owner,
            employer,
            period,
            ada,
            grace,
        }
    }

    fn line(
        earning: EarningType,
        minutes: Option<i64>,
        rate: Option<i64>,
        cents: i64,
        note: &str,
    ) -> PayLineOut {
        PayLineOut {
            earning,
            role_id: None,
            minutes: minutes.map(Minutes),
            quantity: None,
            rate: rate.map(Cents),
            amount: Cents(cents),
            explanation: note.into(),
            source_ids: vec![],
        }
    }

    /// Inserts a run with its workers and lines directly, in the given status. Test setup only: the build and lock
    /// services are covered by the pay run tests.
    async fn insert_run(fx: &Fx, status: &str, lines: &[(Uuid, PayLineOut)]) -> Uuid {
        let run = new_id();
        let at = now();
        let org = fx.owner.organization_id;
        sqlx::query(
            "INSERT INTO pay_runs (id, organization_id, pay_period_id, legal_employer_id, status, gross_cents,
                worker_count, created_by, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, 0, 0, ?, ?, ?)",
        )
        .bind(run)
        .bind(org)
        .bind(fx.period.id)
        .bind(fx.employer)
        .bind(status)
        .bind(new_id())
        .bind(at)
        .bind(at)
        .execute(&fx.store.pool)
        .await
        .unwrap();
        let mut seen: Vec<Uuid> = Vec::new();
        for (position, (worker_id, l)) in lines.iter().enumerate() {
            let earning = serde_json::to_value(l.earning)
                .unwrap()
                .as_str()
                .unwrap()
                .to_string();
            if !seen.contains(worker_id) {
                seen.push(*worker_id);
                sqlx::query(
                    "INSERT INTO pay_run_workers (id, organization_id, pay_run_id, worker_id, worker_type, gross_cents,
                        worked_minutes, warnings, weeks, created_at)
                     VALUES (?, ?, ?, ?, 'employee', 0, 0, '[]', '[]', ?)",
                )
                .bind(new_id())
                .bind(org)
                .bind(run)
                .bind(worker_id)
                .bind(at)
                .execute(&fx.store.pool)
                .await
                .unwrap();
            }
            sqlx::query(
                "INSERT INTO pay_run_lines (id, organization_id, pay_run_id, worker_id, position, earning, role_id,
                    minutes, quantity, rate_cents, amount_cents, explanation, source_ids, for_period_id, created_at)
                 VALUES (?, ?, ?, ?, ?, ?, NULL, ?, NULL, ?, ?, ?, '[]', NULL, ?)",
            )
            .bind(new_id())
            .bind(org)
            .bind(run)
            .bind(worker_id)
            .bind(position as i64)
            .bind(earning)
            .bind(l.minutes.map(|m| m.0))
            .bind(l.rate.map(|c| c.0))
            .bind(l.amount.0)
            .bind(&l.explanation)
            .bind(at)
            .execute(&fx.store.pool)
            .await
            .unwrap();
        }
        run
    }

    async fn run_status(fx: &Fx, run: Uuid) -> String {
        let (s,): (String,) = sqlx::query_as("SELECT status FROM pay_runs WHERE id = ?")
            .bind(run)
            .fetch_one(&fx.store.pool)
            .await
            .unwrap();
        s
    }

    fn sample_lines(fx: &Fx) -> Vec<(Uuid, PayLineOut)> {
        vec![
            (
                fx.ada,
                line(
                    EarningType::Regular,
                    Some(450),
                    Some(2500),
                    18_750,
                    "Regular 7.50h",
                ),
            ),
            (
                fx.ada,
                line(
                    EarningType::Overtime,
                    Some(60),
                    Some(3750),
                    3_750,
                    "Overtime 1h",
                ),
            ),
            (
                fx.grace,
                line(
                    EarningType::Regular,
                    Some(120),
                    Some(3000),
                    6_000,
                    "Regular 2h",
                ),
            ),
        ]
    }

    #[tokio::test]
    async fn profiles_list_builtins_first_and_round_trip() {
        let fx = fixture().await;
        let created = create_profile(&fx.store, &fx.owner, profile_input("Payroll CSV"))
            .await
            .unwrap();
        assert!(!created.builtin);
        assert_eq!(created.organization_id, fx.owner.organization_id);
        let got = get_profile(&fx.store, &fx.owner, created.id).await.unwrap();
        assert_eq!(got.name, "Payroll CSV");
        assert_eq!(got.columns.len(), 3);
        let all = list_profiles(&fx.store, &fx.owner).await.unwrap();
        assert_eq!(all.len(), 3);
        assert!(all[0].builtin && all[1].builtin);
        assert_eq!(all[2].id, created.id);
        let builtin = get_profile(&fx.store, &fx.owner, PATRIOT_PAY_ENTRY_ID)
            .await
            .unwrap();
        assert!(builtin.builtin);
    }

    #[tokio::test]
    async fn profile_update_changes_fields_and_audits() {
        let fx = fixture().await;
        let p = create_profile(&fx.store, &fx.owner, profile_input("Payroll"))
            .await
            .unwrap();
        let patch = UpdateExportProfile {
            name: Some("Payroll v2".into()),
            include_contractors: Some(true),
            date_format: Some("%m/%d/%Y".into()),
            ..Default::default()
        };
        let updated = update_profile(&fx.store, &fx.owner, p.id, patch)
            .await
            .unwrap();
        assert_eq!(updated.name, "Payroll v2");
        assert!(updated.include_contractors);
        assert_eq!(updated.date_format, "%m/%d/%Y");
        assert_eq!(updated.columns.len(), 3);
        let (n,): (i64,) = sqlx::query_as(
            "SELECT COUNT(*) FROM audit_log WHERE action = 'update' AND entity_id = ?",
        )
        .bind(p.id)
        .fetch_one(&fx.store.pool)
        .await
        .unwrap();
        assert_eq!(n, 1);
    }

    #[tokio::test]
    async fn builtins_are_read_only() {
        let fx = fixture().await;
        let patch = UpdateExportProfile {
            name: Some("Mine".into()),
            ..Default::default()
        };
        assert!(matches!(
            update_profile(&fx.store, &fx.owner, GENERIC_CSV_ID, patch).await,
            Err(Error::Conflict(_))
        ));
    }

    #[tokio::test]
    async fn profile_validation_failure_writes_nothing() {
        let fx = fixture().await;
        let mut bad = profile_input("Bad");
        bad.date_format = "%Q".into();
        assert!(matches!(
            create_profile(&fx.store, &fx.owner, bad).await,
            Err(Error::Validation(_))
        ));
        let all = list_profiles(&fx.store, &fx.owner).await.unwrap();
        assert_eq!(all.len(), 2);
    }

    #[tokio::test]
    async fn duplicate_profile_name_is_conflict() {
        let fx = fixture().await;
        create_profile(&fx.store, &fx.owner, profile_input("Same"))
            .await
            .unwrap();
        assert!(matches!(
            create_profile(&fx.store, &fx.owner, profile_input("Same")).await,
            Err(Error::Conflict(_))
        ));
    }

    #[tokio::test]
    async fn profile_permissions_are_enforced() {
        let fx = fixture().await;
        let accountant = actor_with(&fx.store, &fx.owner, &[AccessRole::Accountant]).await;
        assert!(matches!(
            list_profiles(&fx.store, &accountant).await,
            Err(Error::Forbidden(_))
        ));
        assert!(matches!(
            create_profile(&fx.store, &accountant, profile_input("X")).await,
            Err(Error::Forbidden(_))
        ));
        let payroll = actor_with(&fx.store, &fx.owner, &[AccessRole::PayrollAdmin]).await;
        assert!(
            create_profile(&fx.store, &payroll, profile_input("Payroll admin's"))
                .await
                .is_ok()
        );
    }

    #[tokio::test]
    async fn profiles_of_other_organizations_are_invisible() {
        let fx = fixture().await;
        let p = create_profile(&fx.store, &fx.owner, profile_input("Private"))
            .await
            .unwrap();
        let other = Actor {
            organization_id: new_id(),
            ..fx.owner.clone()
        };
        assert!(matches!(
            get_profile(&fx.store, &other, p.id).await,
            Err(Error::NotFound(_))
        ));
        let all = list_profiles(&fx.store, &other).await.unwrap();
        assert_eq!(all.len(), 2, "only the built-ins are visible");
    }

    #[tokio::test]
    async fn export_marks_the_run_exported_and_audits() {
        let fx = fixture().await;
        let run = insert_run(&fx, "locked", &sample_lines(&fx)).await;
        let (name, ct, bytes) = export_run(&fx.store, &fx.owner, run, GENERIC_CSV_ID)
            .await
            .unwrap();
        assert_eq!(name, "pay-run-2026-11-01-generic-csv.csv");
        assert_eq!(ct, "text/csv; charset=utf-8");
        let text = String::from_utf8(bytes).unwrap();
        assert!(text.starts_with("Worker,Last name,First name"));
        assert!(text.contains("Ada Lovelace"));
        assert!(text.contains("P-7"));
        assert_eq!(run_status(&fx, run).await, "exported");
        let (n,): (i64,) = sqlx::query_as(
            "SELECT COUNT(*) FROM audit_log WHERE action = 'export' AND entity_type = 'pay_run' AND entity_id = ?",
        )
        .bind(run)
        .fetch_one(&fx.store.pool)
        .await
        .unwrap();
        assert_eq!(n, 1, "the export writes its own audit row");
    }

    #[tokio::test]
    async fn unlocked_run_cannot_be_exported_but_an_exported_one_downloads_again() {
        let fx = fixture().await;
        let review = insert_run(&fx, "review", &sample_lines(&fx)).await;
        assert!(matches!(
            export_run(&fx.store, &fx.owner, review, GENERIC_CSV_ID).await,
            Err(Error::Conflict(_))
        ));
        assert_eq!(run_status(&fx, review).await, "review");
        // The same run, once locked, exports; exporting it again downloads the file again.
        sqlx::query("UPDATE pay_runs SET status = 'locked' WHERE id = ?")
            .bind(review)
            .execute(&fx.store.pool)
            .await
            .unwrap();
        let first = export_run(&fx.store, &fx.owner, review, GENERIC_CSV_ID)
            .await
            .unwrap();
        let again = export_run(&fx.store, &fx.owner, review, GENERIC_CSV_ID)
            .await
            .unwrap();
        assert_eq!(first.2, again.2);
        assert_eq!(run_status(&fx, review).await, "exported");
    }

    #[tokio::test]
    async fn export_needs_permission_and_known_run_and_profile() {
        let fx = fixture().await;
        let run = insert_run(&fx, "locked", &sample_lines(&fx)).await;
        let manager = actor_with(&fx.store, &fx.owner, &[AccessRole::Manager]).await;
        assert!(matches!(
            export_run(&fx.store, &manager, run, GENERIC_CSV_ID).await,
            Err(Error::Forbidden(_))
        ));
        assert!(matches!(
            export_run(&fx.store, &fx.owner, new_id(), GENERIC_CSV_ID).await,
            Err(Error::NotFound(_))
        ));
        assert!(matches!(
            export_run(&fx.store, &fx.owner, run, new_id()).await,
            Err(Error::NotFound(_))
        ));
        assert_eq!(run_status(&fx, run).await, "locked");
    }

    #[tokio::test]
    async fn patriot_export_pivots_codes_and_leaves_out_contractors() {
        let fx = fixture().await;
        let contractor = worker(
            &fx.store,
            &fx.owner,
            fx.employer,
            "Ted",
            "Vendor",
            WorkerType::Contractor,
        )
        .await;
        let mut lines = sample_lines(&fx);
        lines.push((
            contractor,
            line(EarningType::PerUnit, None, None, 5_000, "50 photos"),
        ));
        let run = insert_run(&fx, "locked", &lines).await;
        let (name, _, bytes) = export_run(&fx.store, &fx.owner, run, PATRIOT_PAY_ENTRY_ID)
            .await
            .unwrap();
        assert_eq!(name, "pay-run-2026-11-01-patriot-pay-entry.csv");
        let text = String::from_utf8(bytes).unwrap();
        let mut rows = text.split("\r\n");
        assert_eq!(
            rows.next().unwrap(),
            "Employee ID,Last Name,First Name,Pay Date,Hourly Hours,Hourly Amount,Overtime Hours,Overtime Amount"
        );
        // Rows follow the worker's last name: Hopper before Lovelace.
        assert_eq!(
            rows.next().unwrap(),
            ",Hopper,Grace,11/20/2026,2.00,60.00,,"
        );
        assert_eq!(
            rows.next().unwrap(),
            "P-7,Lovelace,Ada,11/20/2026,7.50,187.50,1.00,37.50"
        );
        assert_eq!(rows.next().unwrap(), "");
        assert!(!text.contains("Vendor"));
    }

    #[tokio::test]
    async fn worksheet_lists_every_worker_and_the_total() {
        let fx = fixture().await;
        let run = insert_run(&fx, "review", &sample_lines(&fx)).await;
        let html = worksheet(&fx.store, &fx.owner, run).await.unwrap();
        assert!(html.contains("Lovelace, Ada"));
        assert!(html.contains("Hopper, Grace"));
        assert!(html.contains("Pay run Nov 1–15"));
        assert!(html.contains("Amount: $285.00"));
        assert!(html.contains("Hours: 10.50"));
        assert!(html.contains("ID P-7"));
        assert_eq!(
            run_status(&fx, run).await,
            "review",
            "a worksheet does not change the run"
        );
    }

    #[tokio::test]
    async fn worksheet_needs_pay_read() {
        let fx = fixture().await;
        let run = insert_run(&fx, "locked", &sample_lines(&fx)).await;
        let manager = actor_with(&fx.store, &fx.owner, &[AccessRole::Manager]).await;
        assert!(matches!(
            worksheet(&fx.store, &manager, run).await,
            Err(Error::Forbidden(_))
        ));
        let accountant = actor_with(&fx.store, &fx.owner, &[AccessRole::Accountant]).await;
        assert!(worksheet(&fx.store, &accountant, run).await.is_ok());
    }

    #[tokio::test]
    async fn file_names_are_slugged() {
        assert_eq!(
            file_name(d(2026, 11, 1), "Patriot pay entry"),
            "pay-run-2026-11-01-patriot-pay-entry.csv"
        );
        assert_eq!(
            file_name(d(2026, 11, 1), "***"),
            "pay-run-2026-11-01-export.csv"
        );
    }
}
