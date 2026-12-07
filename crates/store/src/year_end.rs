//! Year-end center (WP-408). `prepare` builds one tax form per worker from locked pay runs (W-2) and contractor
//! payments (1099-NEC). `set_status` moves a form along and attaches the filed document. `export_1099_csv` writes
//! the filing-service file with recipient TINs. `me_tax_forms` shows a worker their own forms.
//! `PayManage` writes, `PayRead` reads, and the 1099 export needs `SensitiveRead` from a person.
use std::collections::{BTreeMap, HashSet};

use chrono::{DateTime, NaiveDate, Utc};
use hrms_core::auth::{Actor, Permission};
use hrms_core::ids::new_id;
use hrms_core::money::Cents;
use hrms_core::notifications::NewNotification;
use hrms_core::workers::TinType;
use hrms_core::year_end::*;
use hrms_core::{Error, FieldError, Result};
use serde_json::json;
use sqlx::sqlite::SqliteConnection;
use uuid::Uuid;

use crate::Store;
use crate::audit;
use crate::contractor_payments::totals_by_worker;
use crate::db::{Tx, db_err, now};
use crate::notifications;

const FORM: &str = "year_end_form";
const YEAR: &str = "year_end";

const COLS: &str = "id, organization_id, tax_year, legal_employer_id, worker_id, kind, status, box1_or_wages_cents, document_id, notes, updated_by, created_at, updated_at";

#[derive(sqlx::FromRow)]
struct FormRow {
    id: Uuid,
    organization_id: Uuid,
    tax_year: i32,
    legal_employer_id: Uuid,
    worker_id: Uuid,
    kind: String,
    status: String,
    box1_or_wages_cents: i64,
    document_id: Option<Uuid>,
    notes: Option<String>,
    updated_by: Uuid,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

fn bad_value(column: &str, value: &str) -> Error {
    Error::internal(format!("year_end_forms.{column} has bad value {value:?}"))
}

impl FormRow {
    fn into_form(self) -> Result<YearEndForm> {
        Ok(YearEndForm {
            id: self.id,
            organization_id: self.organization_id,
            tax_year: self.tax_year,
            legal_employer_id: self.legal_employer_id,
            worker_id: self.worker_id,
            kind: FormKind::parse(&self.kind).ok_or_else(|| bad_value("kind", &self.kind))?,
            status: FormStatus::parse(&self.status)
                .ok_or_else(|| bad_value("status", &self.status))?,
            box1_or_wages: Cents(self.box1_or_wages_cents),
            document_id: self.document_id,
            notes: self.notes,
            updated_by: self.updated_by,
            created_at: self.created_at,
            updated_at: self.updated_at,
        })
    }
}

/// First and last day of a tax year.
fn year_bounds(year: i32) -> Result<(NaiveDate, NaiveDate)> {
    validate_tax_year(year)?;
    let bad = || Error::Validation(vec![FieldError::new("year", "is not a valid year")]);
    let from = NaiveDate::from_ymd_opt(year, 1, 1).ok_or_else(bad)?;
    let to = NaiveDate::from_ymd_opt(year, 12, 31).ok_or_else(bad)?;
    Ok((from, to))
}

/// Reads one form in the caller's organization.
async fn load(conn: &mut SqliteConnection, org: Uuid, id: Uuid) -> Result<YearEndForm> {
    sqlx::query_as::<_, FormRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {COLS} FROM year_end_forms WHERE organization_id = ? AND id = ?"
    )))
    .bind(org)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)?
    .ok_or(Error::NotFound(FORM))?
    .into_form()
}

/// Fails with a field error unless the legal employer exists in the organization.
async fn require_employer(conn: &mut SqliteConnection, org: Uuid, id: Uuid) -> Result<()> {
    let found: Option<(i64,)> =
        sqlx::query_as("SELECT 1 FROM legal_employers WHERE organization_id = ? AND id = ?")
            .bind(org)
            .bind(id)
            .fetch_optional(&mut *conn)
            .await
            .map_err(db_err)?;
    found.map(|_| ()).ok_or_else(|| {
        Error::Validation(vec![FieldError::new(
            "legal_employer_id",
            "does not exist in this organization",
        )])
    })
}

/// Employees' gross wages from locked and exported pay runs whose pay date is in the year, reimbursements
/// excluded. Keyed by worker, ordered by worker id.
async fn w2_wages(
    conn: &mut SqliteConnection,
    org: Uuid,
    employer: Uuid,
    from: NaiveDate,
    to: NaiveDate,
) -> Result<BTreeMap<Uuid, Cents>> {
    let gross: Vec<(Uuid, i64)> = sqlx::query_as(
        "SELECT pw.worker_id, SUM(pw.gross_cents)
         FROM pay_run_workers pw
         JOIN pay_runs r ON r.id = pw.pay_run_id AND r.organization_id = pw.organization_id
         JOIN pay_periods p ON p.id = r.pay_period_id AND p.organization_id = r.organization_id
         WHERE r.organization_id = ? AND r.legal_employer_id = ? AND r.status IN ('locked', 'exported')
           AND pw.worker_type = 'employee' AND p.pay_date >= ? AND p.pay_date <= ?
         GROUP BY pw.worker_id",
    )
    .bind(org)
    .bind(employer)
    .bind(from)
    .bind(to)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;
    let reimbursed: Vec<(Uuid, i64)> = sqlx::query_as(
        "SELECT l.worker_id, SUM(l.amount_cents)
         FROM pay_run_lines l
         JOIN pay_runs r ON r.id = l.pay_run_id AND r.organization_id = l.organization_id
         JOIN pay_periods p ON p.id = r.pay_period_id AND p.organization_id = r.organization_id
         WHERE r.organization_id = ? AND r.legal_employer_id = ? AND r.status IN ('locked', 'exported')
           AND l.earning = 'reimbursement' AND p.pay_date >= ? AND p.pay_date <= ?
         GROUP BY l.worker_id",
    )
    .bind(org)
    .bind(employer)
    .bind(from)
    .bind(to)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;
    let mut wages: BTreeMap<Uuid, i64> = gross.into_iter().collect();
    for (worker, amount) in reimbursed {
        if let Some(w) = wages.get_mut(&worker) {
            *w -= amount;
        }
    }
    Ok(wages.into_iter().map(|(w, c)| (w, Cents(c))).collect())
}

/// Workers with a stored TIN. Reads the presence of the value only; nothing is decrypted.
async fn tin_holders(conn: &mut SqliteConnection, org: Uuid) -> Result<HashSet<Uuid>> {
    let rows: Vec<(Uuid,)> = sqlx::query_as(
        "SELECT worker_id FROM worker_sensitive WHERE organization_id = ? AND tin_enc IS NOT NULL",
    )
    .bind(org)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;
    Ok(rows.into_iter().map(|(w,)| w).collect())
}

/// Writes one planned form inside the prepare transaction. Settled forms are left alone. Returns nothing
/// changed when the row already matches the plan.
#[allow(clippy::too_many_arguments)]
async fn upsert_planned(
    tx: &mut Tx,
    actor: &Actor,
    org: Uuid,
    tax_year: i32,
    employer: Uuid,
    worker: Uuid,
    kind: FormKind,
    amount: Cents,
    plan: PlannedForm,
) -> Result<()> {
    let t = now();
    let existing = sqlx::query_as::<_, FormRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {COLS} FROM year_end_forms
         WHERE organization_id = ? AND tax_year = ? AND legal_employer_id = ? AND worker_id = ? AND kind = ?"
    )))
    .bind(org)
    .bind(tax_year)
    .bind(employer)
    .bind(worker)
    .bind(kind.as_str())
    .fetch_optional(&mut **tx)
    .await
    .map_err(db_err)?
    .map(FormRow::into_form)
    .transpose()?;
    match existing {
        Some(before) if is_settled(before.status) => Ok(()),
        Some(before) => {
            if before.status == plan.status
                && before.box1_or_wages == amount
                && before.notes == plan.notes
            {
                return Ok(());
            }
            sqlx::query(
                "UPDATE year_end_forms SET status = ?, box1_or_wages_cents = ?, notes = ?, updated_by = ?, updated_at = ?
                 WHERE organization_id = ? AND id = ?",
            )
            .bind(plan.status.as_str())
            .bind(amount.0)
            .bind(&plan.notes)
            .bind(actor.user_id)
            .bind(t)
            .bind(org)
            .bind(before.id)
            .execute(&mut **tx)
            .await
            .map_err(db_err)?;
            let after = YearEndForm {
                status: plan.status,
                box1_or_wages: amount,
                notes: plan.notes,
                updated_by: actor.user_id,
                updated_at: t,
                ..before.clone()
            };
            audit::record(
                tx,
                actor,
                "prepare",
                FORM,
                after.id,
                Some(&before),
                Some(&after),
            )
            .await
        }
        None => {
            let form = YearEndForm {
                id: new_id(),
                organization_id: org,
                tax_year,
                legal_employer_id: employer,
                worker_id: worker,
                kind,
                status: plan.status,
                box1_or_wages: amount,
                document_id: None,
                notes: plan.notes,
                updated_by: actor.user_id,
                created_at: t,
                updated_at: t,
            };
            sqlx::query(
                "INSERT INTO year_end_forms (id, organization_id, tax_year, legal_employer_id, worker_id, kind, status,
                    box1_or_wages_cents, document_id, notes, updated_by, created_at, updated_at)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(form.id)
            .bind(org)
            .bind(form.tax_year)
            .bind(form.legal_employer_id)
            .bind(form.worker_id)
            .bind(form.kind.as_str())
            .bind(form.status.as_str())
            .bind(form.box1_or_wages.0)
            .bind(form.document_id)
            .bind(&form.notes)
            .bind(form.updated_by)
            .bind(form.created_at)
            .bind(form.updated_at)
            .execute(&mut **tx)
            .await
            .map_err(db_err)?;
            audit::record(
                tx,
                actor,
                "prepare",
                FORM,
                form.id,
                None::<&YearEndForm>,
                Some(&form),
            )
            .await
        }
    }
}

/// Builds the year's forms for one legal employer (`PayManage`). Each employee with locked pay in the year gets
/// a W-2 row; each contractor with reportable payments gets a 1099-NEC row. Rows are upserted; settled forms
/// (filed, delivered, corrected) are never changed. Returns the employer's forms for the year.
pub async fn prepare(
    store: &Store,
    actor: &Actor,
    tax_year: i32,
    input: PrepareYearEnd,
) -> Result<Vec<YearEndForm>> {
    actor.require(Permission::PayManage)?;
    let (from, to) = year_bounds(tax_year)?;
    let org = actor.organization_id;
    let employer = input.legal_employer_id;

    // Reads first, on the pool: no transaction is open yet.
    let (wages, tins) = {
        let mut conn = store.pool.acquire().await.map_err(db_err)?;
        require_employer(&mut conn, org, employer).await?;
        let wages = w2_wages(&mut conn, org, employer, from, to).await?;
        let tins = tin_holders(&mut conn, org).await?;
        (wages, tins)
    };
    let nec = totals_by_worker(store, org, employer, tax_year).await?;

    let mut tx = store.begin().await?;
    for (worker, amount) in wages {
        let plan = plan_form(FormKind::W2, tax_year, amount, tins.contains(&worker));
        upsert_planned(
            &mut tx,
            actor,
            org,
            tax_year,
            employer,
            worker,
            FormKind::W2,
            amount,
            plan,
        )
        .await?;
    }
    for (worker, reportable, _all) in nec {
        let plan = plan_form(
            FormKind::Nec1099,
            tax_year,
            reportable,
            tins.contains(&worker),
        );
        upsert_planned(
            &mut tx,
            actor,
            org,
            tax_year,
            employer,
            worker,
            FormKind::Nec1099,
            reportable,
            plan,
        )
        .await?;
    }
    tx.commit().await.map_err(db_err)?;

    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    forms_for(&mut conn, org, tax_year, Some(employer)).await
}

/// Forms for a year, optionally one legal employer. Ordered by kind, then worker id.
async fn forms_for(
    conn: &mut SqliteConnection,
    org: Uuid,
    tax_year: i32,
    employer: Option<Uuid>,
) -> Result<Vec<YearEndForm>> {
    let rows = sqlx::query_as::<_, FormRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {COLS} FROM year_end_forms
         WHERE organization_id = ? AND tax_year = ? AND (? IS NULL OR legal_employer_id = ?)
         ORDER BY kind, worker_id"
    )))
    .bind(org)
    .bind(tax_year)
    .bind(employer)
    .bind(employer)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;
    rows.into_iter().map(FormRow::into_form).collect()
}

/// The year's forms, optionally for one legal employer (`PayRead`).
pub async fn list_forms(
    store: &Store,
    actor: &Actor,
    tax_year: i32,
    filter: &YearEndFilter,
) -> Result<Vec<YearEndForm>> {
    actor.require(Permission::PayRead)?;
    validate_tax_year(tax_year)?;
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    forms_for(
        &mut conn,
        actor.organization_id,
        tax_year,
        filter.legal_employer_id,
    )
    .await
}

/// Moves a form to a new status and optionally attaches its filed document (`PayManage`). The document must be
/// the form's worker's, in the tax-form category, and not archived. Moving to `delivered` notifies the worker.
pub async fn set_status(
    store: &Store,
    actor: &Actor,
    id: Uuid,
    input: UpdateYearEndForm,
) -> Result<YearEndForm> {
    actor.require(Permission::PayManage)?;
    let org = actor.organization_id;
    let mut tx = store.begin().await?;
    let before = load(&mut tx, org, id).await?;
    let document_id = match input.document_id {
        None => before.document_id,
        Some(doc) => {
            let row: Option<(Option<Uuid>, String, Option<String>)> = sqlx::query_as(
                "SELECT worker_id, category, archived_at FROM documents WHERE organization_id = ? AND id = ?",
            )
            .bind(org)
            .bind(doc)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_err)?;
            let ok = matches!(&row, Some((Some(w), cat, None))
                if *w == before.worker_id && cat == "tax_form");
            if !ok {
                return Err(Error::Validation(vec![FieldError::new(
                    "document_id",
                    "must be an active tax-form document of this worker",
                )]));
            }
            Some(doc)
        }
    };
    let t = now();
    sqlx::query(
        "UPDATE year_end_forms SET status = ?, document_id = ?, updated_by = ?, updated_at = ?
         WHERE organization_id = ? AND id = ?",
    )
    .bind(input.status.as_str())
    .bind(document_id)
    .bind(actor.user_id)
    .bind(t)
    .bind(org)
    .bind(id)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    let after = YearEndForm {
        status: input.status,
        document_id,
        updated_by: actor.user_id,
        updated_at: t,
        ..before.clone()
    };
    if input.status == FormStatus::Delivered && before.status != FormStatus::Delivered {
        notify_worker(&mut tx, org, &after).await?;
    }
    audit::record(
        &mut tx,
        actor,
        "set_status",
        FORM,
        id,
        Some(&before),
        Some(&after),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(after)
}

/// Tells the worker their form is ready: in-app when they have a linked user, by email when they have one.
async fn notify_worker(tx: &mut Tx, org: Uuid, form: &YearEndForm) -> Result<()> {
    let user: Option<(Uuid,)> = sqlx::query_as(
        "SELECT id FROM users WHERE organization_id = ? AND worker_id = ? AND active = 1 LIMIT 1",
    )
    .bind(org)
    .bind(form.worker_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db_err)?;
    let email: Option<(Option<String>,)> =
        sqlx::query_as("SELECT email FROM workers WHERE organization_id = ? AND id = ?")
            .bind(org)
            .bind(form.worker_id)
            .fetch_optional(&mut **tx)
            .await
            .map_err(db_err)?;
    let label = match form.kind {
        FormKind::W2 => "W-2",
        FormKind::Nec1099 => "1099-NEC",
    };
    notifications::notify(
        tx,
        NewNotification {
            organization_id: org,
            user_id: user.map(|(u,)| u),
            email_to: email.and_then(|(e,)| e),
            kind: "tax_form.delivered".into(),
            title: format!("Your {} {label} is ready", form.tax_year),
            body: "Your tax form is available in your portal.".into(),
            link: Some("/me/tax-forms".into()),
        },
    )
    .await
}

/// Row for the 1099 export: the form, the recipient's name and address, and the TIN if one is stored.
#[derive(sqlx::FromRow)]
struct ExportRow {
    worker_id: Uuid,
    status: String,
    box1_or_wages_cents: i64,
    legal_first_name: String,
    legal_last_name: String,
    business_name: Option<String>,
    address_line1: Option<String>,
    address_line2: Option<String>,
    address_city: Option<String>,
    address_state: Option<String>,
    address_postal_code: Option<String>,
    tin_enc: Option<Vec<u8>>,
    tin_type: Option<String>,
}

/// RFC 4180 field: quoted when it holds a comma, quote or line break.
fn csv_field(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

/// Joins the non-empty parts of an address with ", ".
fn join_nonempty(parts: &[Option<&str>]) -> String {
    parts
        .iter()
        .flatten()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(", ")
}

/// The 1099-NEC file for one legal employer and year (`SensitiveRead`, humans only). Covers the forms that are
/// ready or further along. Recipient TINs are decrypted into the file, so the export is audited as
/// "export_1099" without any TIN in the log. A ready form whose TIN has since been removed stops the export.
pub async fn export_1099_csv(
    store: &Store,
    actor: &Actor,
    tax_year: i32,
    legal_employer_id: Uuid,
) -> Result<String> {
    actor.require(Permission::SensitiveRead)?;
    if !actor.is_human() {
        return Err(Error::Forbidden(Permission::SensitiveRead.as_str().into()));
    }
    validate_tax_year(tax_year)?;
    let org = actor.organization_id;

    #[derive(sqlx::FromRow)]
    struct Payer {
        name: String,
        ein: Option<String>,
        address_line1: String,
        address_line2: Option<String>,
        address_city: String,
        address_state: String,
        address_postal_code: String,
    }
    let (payer, rows) = {
        let mut conn = store.pool.acquire().await.map_err(db_err)?;
        require_employer(&mut conn, org, legal_employer_id).await?;
        let payer: Payer = sqlx::query_as(
            "SELECT name, ein, address_line1, address_line2, address_city, address_state, address_postal_code
             FROM legal_employers WHERE organization_id = ? AND id = ?",
        )
        .bind(org)
        .bind(legal_employer_id)
        .fetch_one(&mut *conn)
        .await
        .map_err(db_err)?;
        let rows: Vec<ExportRow> = sqlx::query_as(
            "SELECT f.worker_id, f.status, f.box1_or_wages_cents,
                    w.legal_first_name, w.legal_last_name, w.business_name,
                    w.address_line1, w.address_line2, w.address_city, w.address_state, w.address_postal_code,
                    s.tin_enc, s.tin_type
             FROM year_end_forms f
             JOIN workers w ON w.id = f.worker_id AND w.organization_id = f.organization_id
             LEFT JOIN worker_sensitive s ON s.worker_id = f.worker_id AND s.organization_id = f.organization_id
             WHERE f.organization_id = ? AND f.tax_year = ? AND f.legal_employer_id = ? AND f.kind = 'nec1099'
             ORDER BY w.legal_last_name, w.legal_first_name, f.worker_id",
        )
        .bind(org)
        .bind(tax_year)
        .bind(legal_employer_id)
        .fetch_all(&mut *conn)
        .await
        .map_err(db_err)?;
        (payer, rows)
    };

    let payer_name = payer.name;
    let payer_ein = payer.ein.unwrap_or_default();
    let payer_address = format!(
        "{}, {}, {} {}",
        join_nonempty(&[Some(&payer.address_line1), payer.address_line2.as_deref()]),
        payer.address_city,
        payer.address_state,
        payer.address_postal_code
    );

    let mut out = String::from(
        "payer_name,payer_ein,payer_address,recipient_name,recipient_tin,tin_type,recipient_address,box1_amount\n",
    );
    let mut exported = 0usize;
    for r in rows {
        let status = FormStatus::parse(&r.status).ok_or_else(|| bad_value("status", &r.status))?;
        if !can_export_1099(status) {
            continue;
        }
        let Some(enc) = r.tin_enc.as_deref() else {
            return Err(Error::Conflict(format!(
                "worker {} has a ready 1099-NEC but no TIN: remove the form from the export or add the TIN",
                r.worker_id
            )));
        };
        let tin = store.crypto.decrypt_str(enc)?;
        let tin_type = r
            .tin_type
            .as_deref()
            .and_then(TinType::parse)
            .map(|t| match t {
                TinType::Ssn => "ssn",
                TinType::Ein => "ein",
            })
            .unwrap_or_default();
        let name = match r.business_name.as_deref().map(str::trim) {
            Some(b) if !b.is_empty() => b.to_string(),
            _ => format!("{} {}", r.legal_first_name, r.legal_last_name),
        };
        let address = join_nonempty(&[r.address_line1.as_deref(), r.address_line2.as_deref()]);
        let city_line = join_nonempty(&[r.address_city.as_deref(), r.address_state.as_deref()]);
        let full_address = join_nonempty(&[
            Some(&address),
            Some(&city_line),
            r.address_postal_code.as_deref(),
        ]);
        let amount = hrms_core::year_end::dollars_plain(Cents(r.box1_or_wages_cents));
        let fields = [
            payer_name.as_str(),
            payer_ein.as_str(),
            payer_address.as_str(),
            name.as_str(),
            tin.as_str(),
            tin_type,
            full_address.as_str(),
            amount.as_str(),
        ];
        let line: Vec<String> = fields.iter().map(|f| csv_field(f)).collect();
        out.push_str(&line.join(","));
        out.push('\n');
        exported += 1;
    }

    let mut tx = store.begin().await?;
    audit::record(
        &mut tx,
        actor,
        "export_1099",
        YEAR,
        legal_employer_id,
        None::<&()>,
        Some(&json!({ "tax_year": tax_year, "forms": exported })),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(out)
}

/// The year at a glance (`PayRead`): form counts by kind and status, and each worker's total per kind as
/// prepared (all employers).
pub async fn summary(store: &Store, actor: &Actor, tax_year: i32) -> Result<YearEndSummary> {
    actor.require(Permission::PayRead)?;
    validate_tax_year(tax_year)?;
    let org = actor.organization_id;
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    let counts: Vec<(String, String, i64)> = sqlx::query_as(
        "SELECT kind, status, COUNT(*) FROM year_end_forms
         WHERE organization_id = ? AND tax_year = ? GROUP BY kind, status ORDER BY kind, status",
    )
    .bind(org)
    .bind(tax_year)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;
    let totals: Vec<(Uuid, String, i64)> = sqlx::query_as(
        "SELECT worker_id, kind, SUM(box1_or_wages_cents) FROM year_end_forms
         WHERE organization_id = ? AND tax_year = ? GROUP BY worker_id, kind ORDER BY worker_id, kind",
    )
    .bind(org)
    .bind(tax_year)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;
    Ok(YearEndSummary {
        tax_year,
        counts: counts
            .into_iter()
            .map(|(k, s, n)| {
                Ok(YearEndCount {
                    kind: FormKind::parse(&k).ok_or_else(|| bad_value("kind", &k))?,
                    status: FormStatus::parse(&s).ok_or_else(|| bad_value("status", &s))?,
                    count: n,
                })
            })
            .collect::<Result<_>>()?,
        totals: totals
            .into_iter()
            .map(|(w, k, c)| {
                Ok(WorkerYearTotal {
                    worker_id: w,
                    kind: FormKind::parse(&k).ok_or_else(|| bad_value("kind", &k))?,
                    total: Cents(c),
                })
            })
            .collect::<Result<_>>()?,
    })
}

/// The signed-in worker's own tax forms: those with a document attached (`GET /me/tax-forms`). Anyone with a
/// linked worker record may call it; without one the answer is empty.
pub async fn me_tax_forms(store: &Store, actor: &Actor) -> Result<Vec<YearEndForm>> {
    let Some(worker) = actor.worker_id else {
        return Ok(vec![]);
    };
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    let rows = sqlx::query_as::<_, FormRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {COLS} FROM year_end_forms
         WHERE organization_id = ? AND worker_id = ? AND document_id IS NOT NULL
         ORDER BY tax_year DESC, kind"
    )))
    .bind(actor.organization_id)
    .bind(worker)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;
    rows.into_iter().map(FormRow::into_form).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{actor_with, setup};
    use crate::users::{NewUser, authenticate, create_token, create_user};
    use hrms_core::auth::{AccessRole, ActorType};
    use hrms_core::contractor_payments::{Method, NewContractorPayment};
    use hrms_core::documents::{DocumentCategory, NewDocument};
    use hrms_core::ids::new_id as nid;
    use hrms_core::organization::{Address, NewLegalEmployer};
    use hrms_core::workers::{
        ContractorEntity, FlsaStatus, NewWorker, SensitivePatch, WorkerStatus, WorkerType,
    };

    fn addr() -> Address {
        Address {
            line1: "1 Main St".into(),
            line2: None,
            city: "Orlando".into(),
            state: "FL".into(),
            postal_code: "32801".into(),
        }
    }

    async fn employer(store: &Store, owner: &Actor) -> Uuid {
        crate::organization::create_legal_employer(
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
        .id
    }

    async fn worker(store: &Store, owner: &Actor, emp: Uuid, t: WorkerType) -> Uuid {
        let contractor = t == WorkerType::Contractor;
        crate::workers::create_worker(
            store,
            owner,
            NewWorker {
                legal_first_name: "Ada".into(),
                legal_middle_name: None,
                legal_last_name: "Lovelace".into(),
                preferred_name: None,
                email: Some(format!("{}@test.dev", nid())),
                phone: None,
                address: Some(addr()),
                custom_fields: Default::default(),
                worker_type: t,
                status: WorkerStatus::Candidate,
                legal_employer_id: emp,
                home_location_id: None,
                department_id: None,
                manager_id: None,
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

    async fn with_tin(store: &Store, owner: &Actor, id: Uuid, tin: &str) {
        crate::workers::set_sensitive(
            store,
            owner,
            id,
            SensitivePatch {
                tin: Some(Some(tin.into())),
                tin_type: Some(Some(TinType::Ssn)),
                date_of_birth: None,
                bank_routing: None,
                bank_account: None,
            },
        )
        .await
        .unwrap();
    }

    fn pay(
        worker_id: Uuid,
        employer_id: Uuid,
        cents: i64,
        method: Method,
        on: NaiveDate,
    ) -> NewContractorPayment {
        NewContractorPayment {
            worker_id,
            legal_employer_id: employer_id,
            paid_on: on,
            amount: Cents(cents),
            method,
            reference: None,
            memo: None,
            work_log_ids: vec![],
            event_ids: vec![],
            reportable_1099: None,
        }
    }

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    /// Inserts a pay period and a run in `status` for one legal employer, with one employee line set: gross and
    /// one reimbursement. Direct SQL keeps the fixture small; the pay run services are tested in their own module.
    #[allow(clippy::too_many_arguments)]
    async fn insert_run(
        store: &Store,
        org: Uuid,
        owner_user: Uuid,
        employer: Uuid,
        employee: Uuid,
        pay_date: NaiveDate,
        status: &str,
        gross: i64,
        reimbursement: i64,
    ) {
        let t = now();
        let schedule = nid();
        sqlx::query(
            "INSERT INTO pay_schedules (id, organization_id, legal_employer_id, name, frequency, anchor_start,
                pay_day_offset_days, active, created_at, updated_at)
             VALUES (?, ?, ?, 'Test', 'monthly', '2026-01-01', 0, 1, ?, ?)",
        )
        .bind(schedule)
        .bind(org)
        .bind(employer)
        .bind(t)
        .bind(t)
        .execute(&store.pool)
        .await
        .unwrap();
        let period = nid();
        sqlx::query(
            "INSERT INTO pay_periods (id, organization_id, schedule_id, start_date, end_date, pay_date, status, created_at)
             VALUES (?, ?, ?, ?, ?, ?, 'closed', ?)",
        )
        .bind(period)
        .bind(org)
        .bind(schedule)
        .bind(pay_date)
        .bind(pay_date)
        .bind(pay_date)
        .bind(t)
        .execute(&store.pool)
        .await
        .unwrap();
        let run = nid();
        sqlx::query(
            "INSERT INTO pay_runs (id, organization_id, pay_period_id, legal_employer_id, status, gross_cents,
                worker_count, created_by, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, 1, ?, ?, ?)",
        )
        .bind(run)
        .bind(org)
        .bind(period)
        .bind(employer)
        .bind(status)
        .bind(gross)
        .bind(owner_user)
        .bind(t)
        .bind(t)
        .execute(&store.pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO pay_run_workers (id, organization_id, pay_run_id, worker_id, worker_type, gross_cents,
                worked_minutes, warnings, weeks, created_at)
             VALUES (?, ?, ?, ?, 'employee', ?, 0, '[]', '[]', ?)",
        )
        .bind(nid())
        .bind(org)
        .bind(run)
        .bind(employee)
        .bind(gross)
        .bind(t)
        .execute(&store.pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO pay_run_lines (id, organization_id, pay_run_id, worker_id, position, earning, amount_cents,
                explanation, source_ids, created_at)
             VALUES (?, ?, ?, ?, 1, 'reimbursement', ?, 'expense', '[]', ?)",
        )
        .bind(nid())
        .bind(org)
        .bind(run)
        .bind(employee)
        .bind(reimbursement)
        .bind(t)
        .execute(&store.pool)
        .await
        .unwrap();
    }

    fn prep(employer: Uuid) -> PrepareYearEnd {
        PrepareYearEnd {
            legal_employer_id: employer,
        }
    }

    fn form_for(forms: &[YearEndForm], worker: Uuid, kind: FormKind) -> YearEndForm {
        forms
            .iter()
            .find(|f| f.worker_id == worker && f.kind == kind)
            .cloned()
            .expect("form present")
    }

    #[tokio::test]
    async fn nec_threshold_differs_by_year_and_card_is_excluded() {
        let (store, owner) = setup().await;
        let e = employer(&store, &owner).await;
        let c = worker(&store, &owner, e, WorkerType::Contractor).await;
        with_tin(&store, &owner, c, "123-45-6789").await;
        // $700 by ACH in 2025 (above $600) and in 2026 (below $2,000).
        crate::contractor_payments::record_contractor_payment(
            &store,
            &owner,
            pay(c, e, 70000, Method::Ach, d(2025, 6, 1)),
        )
        .await
        .unwrap();
        let forms_2025 = prepare(&store, &owner, 2025, prep(e)).await.unwrap();
        assert_eq!(
            form_for(&forms_2025, c, FormKind::Nec1099).status,
            FormStatus::DataReady
        );

        crate::contractor_payments::record_contractor_payment(
            &store,
            &owner,
            pay(c, e, 70000, Method::Ach, d(2026, 6, 1)),
        )
        .await
        .unwrap();
        // A card payment never counts toward 1099-NEC, so $5,000 by card leaves 2026 at $700.
        crate::contractor_payments::record_contractor_payment(
            &store,
            &owner,
            pay(c, e, 500000, Method::Card, d(2026, 7, 1)),
        )
        .await
        .unwrap();
        let forms_2026 = prepare(&store, &owner, 2026, prep(e)).await.unwrap();
        let f = form_for(&forms_2026, c, FormKind::Nec1099);
        assert_eq!(f.status, FormStatus::NotStarted);
        assert_eq!(f.box1_or_wages, Cents(70000));
        assert_eq!(f.notes.as_deref(), Some("below threshold"));
    }

    #[tokio::test]
    async fn w2_sums_locked_runs_only_without_reimbursements() {
        let (store, owner) = setup().await;
        let e = employer(&store, &owner).await;
        let emp = worker(&store, &owner, e, WorkerType::Employee).await;
        with_tin(&store, &owner, emp, "123-45-6789").await;
        let org = owner.organization_id;
        // Locked in 2026: gross 300000 including a 20000 reimbursement -> wages 280000.
        insert_run(
            &store,
            org,
            owner.user_id,
            e,
            emp,
            d(2026, 3, 15),
            "locked",
            300000,
            20000,
        )
        .await;
        // Exported counts as locked too: 100000 with no reimbursement.
        insert_run(
            &store,
            org,
            owner.user_id,
            e,
            emp,
            d(2026, 9, 15),
            "exported",
            100000,
            0,
        )
        .await;
        // A draft run and a 2025 run are not in the 2026 total.
        insert_run(
            &store,
            org,
            owner.user_id,
            e,
            emp,
            d(2026, 10, 15),
            "review",
            999999,
            0,
        )
        .await;
        insert_run(
            &store,
            org,
            owner.user_id,
            e,
            emp,
            d(2025, 12, 31),
            "locked",
            555555,
            0,
        )
        .await;

        let forms = prepare(&store, &owner, 2026, prep(e)).await.unwrap();
        let w2 = form_for(&forms, emp, FormKind::W2);
        assert_eq!(w2.box1_or_wages, Cents(380000));
        assert_eq!(w2.status, FormStatus::DataReady);
        assert_eq!(w2.notes, None);
    }

    #[tokio::test]
    async fn missing_tin_keeps_form_not_started_with_note() {
        let (store, owner) = setup().await;
        let e = employer(&store, &owner).await;
        let c = worker(&store, &owner, e, WorkerType::Contractor).await;
        crate::contractor_payments::record_contractor_payment(
            &store,
            &owner,
            pay(c, e, 250000, Method::Check, d(2026, 2, 2)),
        )
        .await
        .unwrap();
        let forms = prepare(&store, &owner, 2026, prep(e)).await.unwrap();
        let f = form_for(&forms, c, FormKind::Nec1099);
        assert_eq!(f.status, FormStatus::NotStarted);
        assert_eq!(f.notes.as_deref(), Some("missing TIN"));

        // Adding the TIN and preparing again makes it ready and clears the note.
        with_tin(&store, &owner, c, "123-45-6789").await;
        let forms = prepare(&store, &owner, 2026, prep(e)).await.unwrap();
        let f = form_for(&forms, c, FormKind::Nec1099);
        assert_eq!(f.status, FormStatus::DataReady);
        assert_eq!(f.notes, None);
    }

    #[tokio::test]
    async fn prepare_needs_pay_manage_and_a_known_employer() {
        let (store, owner) = setup().await;
        let e = employer(&store, &owner).await;
        let manager = actor_with(&store, &owner, &[AccessRole::Manager]).await;
        assert!(matches!(
            prepare(&store, &manager, 2026, prep(e)).await,
            Err(Error::Forbidden(_))
        ));
        assert!(matches!(
            prepare(&store, &owner, 2026, prep(nid())).await,
            Err(Error::Validation(_))
        ));
        assert!(matches!(
            prepare(&store, &owner, 1990, prep(e)).await,
            Err(Error::Validation(_))
        ));
    }

    #[tokio::test]
    async fn settled_forms_are_not_rewritten_by_prepare() {
        let (store, owner) = setup().await;
        let e = employer(&store, &owner).await;
        let c = worker(&store, &owner, e, WorkerType::Contractor).await;
        with_tin(&store, &owner, c, "123-45-6789").await;
        crate::contractor_payments::record_contractor_payment(
            &store,
            &owner,
            pay(c, e, 250000, Method::Ach, d(2026, 2, 2)),
        )
        .await
        .unwrap();
        let forms = prepare(&store, &owner, 2026, prep(e)).await.unwrap();
        let f = form_for(&forms, c, FormKind::Nec1099);
        set_status(
            &store,
            &owner,
            f.id,
            UpdateYearEndForm {
                status: FormStatus::Filed,
                document_id: None,
            },
        )
        .await
        .unwrap();
        // A later payment must not change a filed form.
        crate::contractor_payments::record_contractor_payment(
            &store,
            &owner,
            pay(c, e, 10000, Method::Ach, d(2026, 3, 2)),
        )
        .await
        .unwrap();
        let forms = prepare(&store, &owner, 2026, prep(e)).await.unwrap();
        let f2 = form_for(&forms, c, FormKind::Nec1099);
        assert_eq!(f2.status, FormStatus::Filed);
        assert_eq!(f2.box1_or_wages, Cents(250000));
    }

    async fn tax_document(store: &Store, owner: &Actor, worker: Uuid) -> Uuid {
        crate::documents::upload_document(
            store,
            owner,
            NewDocument {
                worker_id: Some(worker),
                category: DocumentCategory::TaxForm,
                title: "1099-NEC 2026".into(),
                filename: "f1099nec.pdf".into(),
                content_type: "application/pdf".into(),
                content_base64: "JVBERi0=".into(),
                expires_on: None,
                confidential: false,
            },
        )
        .await
        .unwrap()
        .id
    }

    #[tokio::test]
    async fn worker_sees_own_delivered_form_and_is_notified() {
        let (store, owner) = setup().await;
        let e = employer(&store, &owner).await;
        let c = worker(&store, &owner, e, WorkerType::Contractor).await;
        let other = worker(&store, &owner, e, WorkerType::Contractor).await;
        with_tin(&store, &owner, c, "123-45-6789").await;
        crate::contractor_payments::record_contractor_payment(
            &store,
            &owner,
            pay(c, e, 250000, Method::Ach, d(2026, 2, 2)),
        )
        .await
        .unwrap();
        let forms = prepare(&store, &owner, 2026, prep(e)).await.unwrap();
        let f = form_for(&forms, c, FormKind::Nec1099);

        // A document that belongs to someone else is refused.
        let wrong = tax_document(&store, &owner, other).await;
        assert!(matches!(
            set_status(
                &store,
                &owner,
                f.id,
                UpdateYearEndForm {
                    status: FormStatus::Delivered,
                    document_id: Some(wrong)
                }
            )
            .await,
            Err(Error::Validation(_))
        ));

        // The contractor's login is created before delivery so the notification reaches it.
        let u = create_user(
            &store,
            &owner,
            NewUser {
                email: format!("{}@test.dev", nid()),
                display_name: "Ada".into(),
                password: None,
                roles: vec![AccessRole::Employee],
                worker_id: Some(c),
            },
        )
        .await
        .unwrap();
        let t = create_token(&store, &owner, u.id, "test", ActorType::User)
            .await
            .unwrap();

        let doc = tax_document(&store, &owner, c).await;
        set_status(
            &store,
            &owner,
            f.id,
            UpdateYearEndForm {
                status: FormStatus::Delivered,
                document_id: Some(doc),
            },
        )
        .await
        .unwrap();

        let me = authenticate(&store, &t).await.unwrap();
        let mine = me_tax_forms(&store, &me).await.unwrap();
        assert_eq!(mine.len(), 1);
        assert_eq!(mine[0].status, FormStatus::Delivered);

        let n: (i64,) = sqlx::query_as(
            "SELECT COUNT(*) FROM notifications WHERE user_id = ? AND kind = 'tax_form.delivered'",
        )
        .bind(u.id)
        .fetch_one(&store.pool)
        .await
        .unwrap();
        assert_eq!(n.0, 1);

        // Another worker sees nothing; a worker with no record sees nothing.
        let outsider = actor_with(&store, &owner, &[AccessRole::Employee]).await;
        assert!(me_tax_forms(&store, &outsider).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn export_needs_sensitive_read_and_a_human() {
        let (store, owner) = setup().await;
        let e = employer(&store, &owner).await;
        let c = worker(&store, &owner, e, WorkerType::Contractor).await;
        with_tin(&store, &owner, c, "123-45-6789").await;
        crate::contractor_payments::record_contractor_payment(
            &store,
            &owner,
            pay(c, e, 250000, Method::Ach, d(2026, 2, 2)),
        )
        .await
        .unwrap();
        prepare(&store, &owner, 2026, prep(e)).await.unwrap();

        let manager = actor_with(&store, &owner, &[AccessRole::Manager]).await;
        assert!(matches!(
            export_1099_csv(&store, &manager, 2026, e).await,
            Err(Error::Forbidden(_))
        ));

        // An agent token, even one owned by a payroll admin, is refused.
        let agent_user = create_user(
            &store,
            &owner,
            NewUser {
                email: format!("{}@test.dev", nid()),
                display_name: "Bot".into(),
                password: None,
                roles: vec![AccessRole::PayrollAdmin],
                worker_id: None,
            },
        )
        .await
        .unwrap();
        let t = create_token(&store, &owner, agent_user.id, "bot", ActorType::Agent)
            .await
            .unwrap();
        let agent = authenticate(&store, &t).await.unwrap();
        assert!(matches!(
            export_1099_csv(&store, &agent, 2026, e).await,
            Err(Error::Forbidden(_))
        ));
    }

    #[tokio::test]
    async fn export_writes_decrypted_tin_and_audits_without_it() {
        let (store, owner) = setup().await;
        let e = employer(&store, &owner).await;
        let c = worker(&store, &owner, e, WorkerType::Contractor).await;
        with_tin(&store, &owner, c, "123-45-6789").await;
        crate::contractor_payments::record_contractor_payment(
            &store,
            &owner,
            pay(c, e, 250000, Method::Ach, d(2026, 2, 2)),
        )
        .await
        .unwrap();
        let forms = prepare(&store, &owner, 2026, prep(e)).await.unwrap();
        let f = form_for(&forms, c, FormKind::Nec1099);
        set_status(
            &store,
            &owner,
            f.id,
            UpdateYearEndForm {
                status: FormStatus::Filed,
                document_id: None,
            },
        )
        .await
        .unwrap();

        let csv = export_1099_csv(&store, &owner, 2026, e).await.unwrap();
        let mut lines = csv.lines();
        assert_eq!(
            lines.next().unwrap(),
            "payer_name,payer_ein,payer_address,recipient_name,recipient_tin,tin_type,recipient_address,box1_amount"
        );
        let row = lines.next().unwrap();
        assert!(row.starts_with(
            "Studio LLC,12-3456789,\"1 Main St, Orlando, FL 32801\",Ada Lovelace,123-45-6789,ssn,"
        ));
        assert!(row.ends_with(",2500.00"));
        assert!(lines.next().is_none());

        let logged: (String,) = sqlx::query_as(
            "SELECT after_json FROM audit_log WHERE action = 'export_1099' AND organization_id = ?",
        )
        .bind(owner.organization_id)
        .fetch_one(&store.pool)
        .await
        .unwrap();
        assert!(!logged.0.contains("123-45-6789"));
        assert!(!logged.0.contains("6789"));
    }

    #[tokio::test]
    async fn summary_counts_and_totals() {
        let (store, owner) = setup().await;
        let e = employer(&store, &owner).await;
        let c = worker(&store, &owner, e, WorkerType::Contractor).await;
        with_tin(&store, &owner, c, "123-45-6789").await;
        crate::contractor_payments::record_contractor_payment(
            &store,
            &owner,
            pay(c, e, 250000, Method::Ach, d(2026, 2, 2)),
        )
        .await
        .unwrap();
        prepare(&store, &owner, 2026, prep(e)).await.unwrap();
        let s = summary(&store, &owner, 2026).await.unwrap();
        assert_eq!(
            s.counts,
            vec![YearEndCount {
                kind: FormKind::Nec1099,
                status: FormStatus::DataReady,
                count: 1
            }]
        );
        assert_eq!(
            s.totals,
            vec![WorkerYearTotal {
                worker_id: c,
                kind: FormKind::Nec1099,
                total: Cents(250000)
            }]
        );
        let empty = summary(&store, &owner, 2030).await.unwrap();
        assert!(empty.counts.is_empty() && empty.totals.is_empty());
    }

    #[tokio::test]
    async fn other_organizations_cannot_see_forms() {
        let (store, owner) = setup().await;
        let e = employer(&store, &owner).await;
        let c = worker(&store, &owner, e, WorkerType::Contractor).await;
        with_tin(&store, &owner, c, "123-45-6789").await;
        crate::contractor_payments::record_contractor_payment(
            &store,
            &owner,
            pay(c, e, 250000, Method::Ach, d(2026, 2, 2)),
        )
        .await
        .unwrap();
        let forms = prepare(&store, &owner, 2026, prep(e)).await.unwrap();
        let f = form_for(&forms, c, FormKind::Nec1099);

        let b = crate::testing::bootstrap(&store).await;
        let outsider = authenticate(&store, &b.token).await.unwrap();
        assert!(
            list_forms(&store, &outsider, 2026, &YearEndFilter::default())
                .await
                .unwrap()
                .is_empty()
        );
        assert!(matches!(
            set_status(
                &store,
                &outsider,
                f.id,
                UpdateYearEndForm {
                    status: FormStatus::Filed,
                    document_id: None
                }
            )
            .await,
            Err(Error::NotFound(_))
        ));
        assert!(matches!(
            export_1099_csv(&store, &outsider, 2026, e).await,
            Err(Error::Validation(_))
        ));
        assert!(
            summary(&store, &outsider, 2026)
                .await
                .unwrap()
                .counts
                .is_empty()
        );
    }
}
