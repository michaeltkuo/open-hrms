//! Offers (v0.2 WP-210). Reads need `OffersRead`, writes need `OffersWrite`. The public functions
//! (`public_*`) take no actor: the one-time link token is the credential. Accepting runs as the
//! system actor of the offer's organization, inside one transaction, through the `*_in_tx` helpers.
//!
//! Lock discipline: a function holding a transaction or a pool connection never calls a service that
//! takes the pool again (the in-memory test store has one connection). Helpers take `&mut SqliteConnection`.
use chrono::{DateTime, NaiveDate, Utc};
use hrms_core::accounts::{hash_link_token, new_link_token};
use hrms_core::agreements::{NewAgreement, Warning, warnings};
use hrms_core::auth::{Actor, Permission};
use hrms_core::documents::DocumentCategory;
use hrms_core::ids::new_id;
use hrms_core::notifications::NewNotification;
use hrms_core::offers::*;
use hrms_core::organization::Address;
use hrms_core::personnel_actions::{ActionStatus, ActionType, NewPersonnelAction};
use hrms_core::signatures::{CONSENT_TEXT, SignInput, certificate_html, sha256_hex, validate_sign};
use hrms_core::templates::{MergeContext, TemplateKind, html_page, render_html, validate_body};
use hrms_core::validate::Validator;
use hrms_core::workers::{
    ContractorEntity, EmploymentChange, FlsaStatus, NewWorker, WorkerStatus, WorkerType,
};
use hrms_core::{Error, FieldError, Result};
use serde_json::json;
use sqlx::sqlite::SqliteConnection;
use uuid::Uuid;

use crate::Store;
use crate::accounts;
use crate::agreements;
use crate::audit;
use crate::db::{db_err, now};
use crate::documents;
use crate::notifications::{notify, notify_permission_holders, public_url};
use crate::onboarding;
use crate::personnel_actions;
use crate::signatures::{SignatureRecord, record_signature_in_tx};
use crate::workers;

const ENTITY: &str = "offer";
const COLS: &str = "id, organization_id, worker_id, candidate_first_name, candidate_last_name, candidate_email, worker_type, flsa_status, contractor_entity, business_name, legal_employer_id, home_location_id, department_id, manager_id, template_id, role_ids, pay_lines, start_date, expires_on, custom_clauses, status, letter_html, letter_sha256, link_token_hash, sent_at, responded_at, signature_id, document_id, decline_reason, created_by, created_at, updated_at";

/// Database row. Column names match `COLS`.
#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    organization_id: Uuid,
    worker_id: Option<Uuid>,
    candidate_first_name: String,
    candidate_last_name: String,
    candidate_email: String,
    worker_type: String,
    flsa_status: Option<String>,
    contractor_entity: Option<String>,
    business_name: Option<String>,
    legal_employer_id: Uuid,
    home_location_id: Option<Uuid>,
    department_id: Option<Uuid>,
    manager_id: Option<Uuid>,
    template_id: Uuid,
    role_ids: String,
    pay_lines: String,
    start_date: NaiveDate,
    expires_on: NaiveDate,
    custom_clauses: Option<String>,
    status: String,
    letter_html: Option<String>,
    letter_sha256: Option<String>,
    link_token_hash: Option<String>,
    sent_at: Option<DateTime<Utc>>,
    responded_at: Option<DateTime<Utc>>,
    signature_id: Option<Uuid>,
    document_id: Option<Uuid>,
    decline_reason: Option<String>,
    created_by: Uuid,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

/// An offer plus the fields that never leave the server (the frozen letter and the link token hash).
#[derive(Debug, Clone)]
struct Stored {
    offer: Offer,
    letter_html: Option<String>,
    token_hash: Option<String>,
}

fn bad_value(field: &str, value: &str) -> Error {
    Error::Internal(format!("unknown {field} in database: {value}"))
}

fn into_stored(r: Row) -> Result<Stored> {
    let worker_type = WorkerType::parse(&r.worker_type)
        .ok_or_else(|| bad_value("worker_type", &r.worker_type))?;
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
    let status =
        OfferStatus::parse(&r.status).ok_or_else(|| bad_value("offer status", &r.status))?;
    Ok(Stored {
        offer: Offer {
            id: r.id,
            organization_id: r.organization_id,
            worker_id: r.worker_id,
            candidate_first_name: r.candidate_first_name,
            candidate_last_name: r.candidate_last_name,
            candidate_email: r.candidate_email,
            worker_type,
            flsa_status,
            contractor_entity,
            business_name: r.business_name,
            legal_employer_id: r.legal_employer_id,
            home_location_id: r.home_location_id,
            department_id: r.department_id,
            manager_id: r.manager_id,
            template_id: r.template_id,
            role_ids: serde_json::from_str(&r.role_ids).map_err(Error::internal)?,
            pay_lines: serde_json::from_str(&r.pay_lines).map_err(Error::internal)?,
            start_date: r.start_date,
            expires_on: r.expires_on,
            custom_clauses: r.custom_clauses,
            status,
            sent_at: r.sent_at,
            responded_at: r.responded_at,
            signature_id: r.signature_id,
            document_id: r.document_id,
            decline_reason: r.decline_reason,
            letter_sha256: r.letter_sha256,
            created_by: r.created_by,
            created_at: r.created_at,
            updated_at: r.updated_at,
        },
        letter_html: r.letter_html,
        token_hash: r.link_token_hash,
    })
}

/// Inserts a new offer row (all columns).
async fn insert(conn: &mut SqliteConnection, s: &Stored) -> Result<()> {
    let o = &s.offer;
    let placeholders = COLS.split(',').map(|_| "?").collect::<Vec<_>>().join(", ");
    let sql = format!("INSERT INTO offers ({COLS}) VALUES ({placeholders})");
    sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(o.id)
        .bind(o.organization_id)
        .bind(o.worker_id)
        .bind(&o.candidate_first_name)
        .bind(&o.candidate_last_name)
        .bind(&o.candidate_email)
        .bind(o.worker_type.as_str())
        .bind(o.flsa_status.map(FlsaStatus::as_str))
        .bind(o.contractor_entity.map(ContractorEntity::as_str))
        .bind(&o.business_name)
        .bind(o.legal_employer_id)
        .bind(o.home_location_id)
        .bind(o.department_id)
        .bind(o.manager_id)
        .bind(o.template_id)
        .bind(serde_json::to_string(&o.role_ids).map_err(Error::internal)?)
        .bind(serde_json::to_string(&o.pay_lines).map_err(Error::internal)?)
        .bind(o.start_date)
        .bind(o.expires_on)
        .bind(&o.custom_clauses)
        .bind(o.status.as_str())
        .bind(&s.letter_html)
        .bind(&o.letter_sha256)
        .bind(&s.token_hash)
        .bind(o.sent_at)
        .bind(o.responded_at)
        .bind(o.signature_id)
        .bind(o.document_id)
        .bind(&o.decline_reason)
        .bind(o.created_by)
        .bind(o.created_at)
        .bind(o.updated_at)
        .execute(&mut *conn)
        .await
        .map_err(db_err)?;
    Ok(())
}

/// Writes every mutable column of an existing offer.
async fn write(conn: &mut SqliteConnection, s: &Stored) -> Result<()> {
    let o = &s.offer;
    sqlx::query(
        "UPDATE offers SET worker_id = ?, candidate_first_name = ?, candidate_last_name = ?, candidate_email = ?,
         worker_type = ?, flsa_status = ?, contractor_entity = ?, business_name = ?, legal_employer_id = ?,
         home_location_id = ?, department_id = ?, manager_id = ?, template_id = ?, role_ids = ?, pay_lines = ?,
         start_date = ?, expires_on = ?, custom_clauses = ?, status = ?, letter_html = ?, letter_sha256 = ?,
         link_token_hash = ?, sent_at = ?, responded_at = ?, signature_id = ?, document_id = ?,
         decline_reason = ?, updated_at = ?
         WHERE organization_id = ? AND id = ?",
    )
    .bind(o.worker_id)
    .bind(&o.candidate_first_name)
    .bind(&o.candidate_last_name)
    .bind(&o.candidate_email)
    .bind(o.worker_type.as_str())
    .bind(o.flsa_status.map(FlsaStatus::as_str))
    .bind(o.contractor_entity.map(ContractorEntity::as_str))
    .bind(&o.business_name)
    .bind(o.legal_employer_id)
    .bind(o.home_location_id)
    .bind(o.department_id)
    .bind(o.manager_id)
    .bind(o.template_id)
    .bind(serde_json::to_string(&o.role_ids).map_err(Error::internal)?)
    .bind(serde_json::to_string(&o.pay_lines).map_err(Error::internal)?)
    .bind(o.start_date)
    .bind(o.expires_on)
    .bind(&o.custom_clauses)
    .bind(o.status.as_str())
    .bind(&s.letter_html)
    .bind(&o.letter_sha256)
    .bind(&s.token_hash)
    .bind(o.sent_at)
    .bind(o.responded_at)
    .bind(o.signature_id)
    .bind(o.document_id)
    .bind(&o.decline_reason)
    .bind(o.updated_at)
    .bind(o.organization_id)
    .bind(o.id)
    .execute(&mut *conn)
    .await
    .map_err(db_err)?;
    Ok(())
}

/// One offer in the actor's organization, whatever its status.
async fn fetch(conn: &mut SqliteConnection, org: Uuid, id: Uuid) -> Result<Stored> {
    sqlx::query_as::<_, Row>(sqlx::AssertSqlSafe(format!(
        "SELECT {COLS} FROM offers WHERE organization_id = ? AND id = ?"
    )))
    .bind(org)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)?
    .ok_or(Error::NotFound(ENTITY))
    .and_then(into_stored)
}

/// The offer behind a link token, if it is still open: status `sent` and not past its expiry date.
/// Anything else is NotFound, so a used, voided or expired link reveals nothing.
async fn find_open_by_token(
    conn: &mut SqliteConnection,
    token: &str,
    today: NaiveDate,
) -> Result<Stored> {
    let row = sqlx::query_as::<_, Row>(sqlx::AssertSqlSafe(format!(
        "SELECT {COLS} FROM offers WHERE link_token_hash = ? AND status = 'sent'"
    )))
    .bind(hash_link_token(token))
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)?
    .ok_or(Error::NotFound(ENTITY))?;
    let s = into_stored(row)?;
    if s.offer.expires_on < today {
        return Err(Error::NotFound(ENTITY));
    }
    Ok(s)
}

/// Trims text, lowercases the email and turns blank optional text into `None`.
fn normalize(mut n: NewOffer) -> NewOffer {
    n.candidate_first_name = n.candidate_first_name.trim().to_string();
    n.candidate_last_name = n.candidate_last_name.trim().to_string();
    n.candidate_email = n.candidate_email.trim().to_lowercase();
    n.business_name = n.business_name.filter(|s| !s.trim().is_empty());
    n.custom_clauses = n.custom_clauses.filter(|s| !s.trim().is_empty());
    n
}

fn new_from(o: &Offer) -> NewOffer {
    NewOffer {
        candidate_first_name: o.candidate_first_name.clone(),
        candidate_last_name: o.candidate_last_name.clone(),
        candidate_email: o.candidate_email.clone(),
        worker_type: o.worker_type,
        flsa_status: o.flsa_status,
        contractor_entity: o.contractor_entity,
        business_name: o.business_name.clone(),
        legal_employer_id: o.legal_employer_id,
        home_location_id: o.home_location_id,
        department_id: o.department_id,
        manager_id: o.manager_id,
        template_id: o.template_id,
        role_ids: o.role_ids.clone(),
        pay_lines: o.pay_lines.clone(),
        start_date: o.start_date,
        expires_on: o.expires_on,
        custom_clauses: o.custom_clauses.clone(),
    }
}

/// Applies the fields present in an update to the current terms.
fn apply(mut n: NewOffer, u: UpdateOffer) -> NewOffer {
    if let Some(v) = u.candidate_first_name {
        n.candidate_first_name = v;
    }
    if let Some(v) = u.candidate_last_name {
        n.candidate_last_name = v;
    }
    if let Some(v) = u.candidate_email {
        n.candidate_email = v;
    }
    if let Some(v) = u.worker_type {
        n.worker_type = v;
    }
    if let Some(v) = u.flsa_status {
        n.flsa_status = v;
    }
    if let Some(v) = u.contractor_entity {
        n.contractor_entity = v;
    }
    if let Some(v) = u.business_name {
        n.business_name = v;
    }
    if let Some(v) = u.legal_employer_id {
        n.legal_employer_id = v;
    }
    if let Some(v) = u.home_location_id {
        n.home_location_id = v;
    }
    if let Some(v) = u.department_id {
        n.department_id = v;
    }
    if let Some(v) = u.manager_id {
        n.manager_id = v;
    }
    if let Some(v) = u.template_id {
        n.template_id = v;
    }
    if let Some(v) = u.role_ids {
        n.role_ids = v;
    }
    if let Some(v) = u.pay_lines {
        n.pay_lines = v;
    }
    if let Some(v) = u.start_date {
        n.start_date = v;
    }
    if let Some(v) = u.expires_on {
        n.expires_on = v;
    }
    if let Some(v) = u.custom_clauses {
        n.custom_clauses = v;
    }
    n
}

/// Copies the terms of `n` onto `o`, keeping the status and the response fields.
fn with_terms(mut o: Offer, n: NewOffer) -> Offer {
    o.candidate_first_name = n.candidate_first_name;
    o.candidate_last_name = n.candidate_last_name;
    o.candidate_email = n.candidate_email;
    o.worker_type = n.worker_type;
    o.flsa_status = n.flsa_status;
    o.contractor_entity = n.contractor_entity;
    o.business_name = n.business_name;
    o.legal_employer_id = n.legal_employer_id;
    o.home_location_id = n.home_location_id;
    o.department_id = n.department_id;
    o.manager_id = n.manager_id;
    o.template_id = n.template_id;
    o.role_ids = n.role_ids;
    o.pay_lines = n.pay_lines;
    o.start_date = n.start_date;
    o.expires_on = n.expires_on;
    o.custom_clauses = n.custom_clauses;
    o
}

fn full_name(o: &Offer) -> String {
    format!("{} {}", o.candidate_first_name, o.candidate_last_name)
}

fn date_text(d: NaiveDate) -> String {
    d.format("%B %-d, %Y").to_string()
}

fn one_line(a: &Address) -> String {
    let mut street = a.line1.clone();
    if let Some(l2) = &a.line2 {
        street.push_str(", ");
        street.push_str(l2);
    }
    format!("{street}, {}, {} {}", a.city, a.state, a.postal_code)
}

/// Whether a row with this id is active (`Some(true)`), inactive (`Some(false)`) or missing (`None`).
async fn active_flag(
    conn: &mut SqliteConnection,
    table: &'static str,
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

/// A template's kind, body and active flag, if it exists in the organization.
async fn template(
    conn: &mut SqliteConnection,
    org: Uuid,
    id: Uuid,
) -> Result<Option<(TemplateKind, String, bool)>> {
    let row = sqlx::query_as::<_, (String, String, bool)>(
        "SELECT kind, body, active FROM templates WHERE organization_id = ? AND id = ?",
    )
    .bind(org)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)?;
    row.map(
        |(kind, body, active)| -> Result<(TemplateKind, String, bool)> {
            let kind =
                TemplateKind::parse(&kind).ok_or_else(|| bad_value("template kind", &kind))?;
            Ok((kind, body, active))
        },
    )
    .transpose()
}

fn ref_problem(
    errs: &mut Vec<FieldError>,
    field: String,
    found: Option<bool>,
    require_active: bool,
) {
    match found {
        None => errs.push(FieldError::new(field, "does not exist")),
        Some(false) if require_active => errs.push(FieldError::new(field, "is inactive")),
        Some(_) => {}
    }
}

/// Every reference in the terms must exist in the organization. With `require_active` (sending),
/// each must also be active. The template kind must match the worker type.
async fn check_refs(
    conn: &mut SqliteConnection,
    org: Uuid,
    n: &NewOffer,
    require_active: bool,
) -> Result<()> {
    let mut errs = Vec::new();
    let found = active_flag(&mut *conn, "legal_employers", org, n.legal_employer_id).await?;
    ref_problem(&mut errs, "legal_employer_id".into(), found, require_active);
    if let Some(id) = n.home_location_id {
        let found = active_flag(&mut *conn, "work_locations", org, id).await?;
        ref_problem(&mut errs, "home_location_id".into(), found, require_active);
    }
    if let Some(id) = n.department_id {
        let found = active_flag(&mut *conn, "departments", org, id).await?;
        ref_problem(&mut errs, "department_id".into(), found, require_active);
    }
    if let Some(id) = n.manager_id {
        let found = worker_name(&mut *conn, org, id).await?.map(|_| true);
        ref_problem(&mut errs, "manager_id".into(), found, false);
    }
    match template(&mut *conn, org, n.template_id).await? {
        None => errs.push(FieldError::new("template_id", "does not exist")),
        Some((kind, _, active)) => {
            let wanted = match n.worker_type {
                WorkerType::Employee => TemplateKind::OfferLetter,
                WorkerType::Contractor => TemplateKind::ContractorAgreement,
            };
            if kind != wanted {
                errs.push(FieldError::new(
                    "template_id",
                    format!("must be a {} template", wanted.as_str()),
                ));
            } else if !active && require_active {
                errs.push(FieldError::new("template_id", "is inactive"));
            }
        }
    }
    for (i, id) in n.role_ids.iter().enumerate() {
        let found = active_flag(&mut *conn, "job_roles", org, *id).await?;
        ref_problem(&mut errs, format!("role_ids[{i}]"), found, require_active);
    }
    for (i, line) in n.pay_lines.iter().enumerate() {
        if let Some(id) = line.role_id {
            let found = active_flag(&mut *conn, "job_roles", org, id).await?;
            ref_problem(
                &mut errs,
                format!("pay_lines[{i}].role_id"),
                found,
                require_active,
            );
        }
    }
    if errs.is_empty() {
        Ok(())
    } else {
        Err(Error::Validation(errs))
    }
}

/// `(first, preferred, last)` of a worker, if it exists in the organization.
async fn worker_name(
    conn: &mut SqliteConnection,
    org: Uuid,
    id: Uuid,
) -> Result<Option<(String, Option<String>, String)>> {
    sqlx::query_as::<_, (String, Option<String>, String)>(
        "SELECT legal_first_name, preferred_name, legal_last_name FROM workers
         WHERE organization_id = ? AND id = ?",
    )
    .bind(org)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)
}

async fn org_name(conn: &mut SqliteConnection, org: Uuid) -> Result<String> {
    sqlx::query_scalar::<_, String>("SELECT name FROM organizations WHERE id = ?")
        .bind(org)
        .fetch_one(&mut *conn)
        .await
        .map_err(db_err)
}

/// A job role's name, if it exists in the organization.
async fn role_name(conn: &mut SqliteConnection, org: Uuid, id: Uuid) -> Result<Option<String>> {
    sqlx::query_scalar::<_, String>(
        "SELECT name FROM job_roles WHERE organization_id = ? AND id = ?",
    )
    .bind(org)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)
}

/// Renders the full letter page for `n` from a template body. Every value is escaped by the renderer;
/// pay terms and custom clauses are built here and inserted as HTML.
async fn render_letter(
    conn: &mut SqliteConnection,
    org: Uuid,
    n: &NewOffer,
    body: &str,
    today: NaiveDate,
) -> Result<String> {
    let mut ctx = MergeContext::new();
    ctx.insert("organization.name".into(), org_name(&mut *conn, org).await?);
    let employer = sqlx::query_as::<_, (String, String, Option<String>, String, String, String)>(
        "SELECT name, address_line1, address_line2, address_city, address_state, address_postal_code
         FROM legal_employers WHERE organization_id = ? AND id = ?",
    )
    .bind(org)
    .bind(n.legal_employer_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)?;
    let (employer_name, employer_address) = match employer {
        Some((name, l1, l2, city, state, zip)) => (
            name,
            one_line(&Address {
                line1: l1,
                line2: l2,
                city,
                state,
                postal_code: zip,
            }),
        ),
        None => (String::new(), String::new()),
    };
    ctx.insert("legal_employer.name".into(), employer_name);
    ctx.insert("legal_employer.address".into(), employer_address);

    let full = format!("{} {}", n.candidate_first_name, n.candidate_last_name);
    ctx.insert(
        "candidate.first_name".into(),
        n.candidate_first_name.clone(),
    );
    ctx.insert("candidate.last_name".into(), n.candidate_last_name.clone());
    ctx.insert("candidate.full_name".into(), full.clone());
    ctx.insert("candidate.email".into(), n.candidate_email.clone());
    ctx.insert("offer.worker_type".into(), n.worker_type.as_str().into());
    ctx.insert("offer.start_date".into(), date_text(n.start_date));
    ctx.insert("offer.expires_on".into(), date_text(n.expires_on));

    let mut roles = Vec::new();
    for id in &n.role_ids {
        if let Some(name) = role_name(&mut *conn, org, *id).await? {
            roles.push(name);
        }
    }
    let mut role_names = std::collections::BTreeMap::new();
    for line in &n.pay_lines {
        if let Some(id) = line.role_id
            && let Some(name) = role_name(&mut *conn, org, id).await?
        {
            role_names.insert(id, name);
        }
    }
    ctx.insert("offer.roles".into(), roles.join(", "));

    let location = match n.home_location_id {
        Some(id) => sqlx::query_scalar::<_, String>(
            "SELECT name FROM work_locations WHERE organization_id = ? AND id = ?",
        )
        .bind(org)
        .bind(id)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db_err)?
        .unwrap_or_default(),
        None => String::new(),
    };
    ctx.insert("offer.location".into(), location);
    let department = match n.department_id {
        Some(id) => sqlx::query_scalar::<_, String>(
            "SELECT name FROM departments WHERE organization_id = ? AND id = ?",
        )
        .bind(org)
        .bind(id)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db_err)?
        .unwrap_or_default(),
        None => String::new(),
    };
    ctx.insert("offer.department".into(), department);
    let manager = match n.manager_id {
        Some(id) => worker_name(&mut *conn, org, id)
            .await?
            .map(|(first, preferred, last)| preferred.unwrap_or(format!("{first} {last}")))
            .unwrap_or_default(),
        None => String::new(),
    };
    ctx.insert("offer.manager".into(), manager);
    ctx.insert(
        "offer.pay_terms_html".into(),
        pay_terms_html(&n.pay_lines, &role_names),
    );
    let clauses = match &n.custom_clauses {
        Some(text) => {
            validate_body(text).map_err(|_| {
                Error::Validation(vec![FieldError::new(
                    "custom_clauses",
                    "has an empty clause or an unknown merge field",
                )])
            })?;
            render_html(text, &ctx)
        }
        None => String::new(),
    };
    ctx.insert("offer.custom_clauses_html".into(), clauses);
    ctx.insert("today".into(), date_text(today));

    let fragment = render_html(body, &ctx);
    Ok(html_page(&format!("Offer letter for {full}"), &fragment))
}

/// Creates a draft offer. Checks the references and the template kind.
pub async fn create_offer(store: &Store, actor: &Actor, input: NewOffer) -> Result<Offer> {
    actor.require(Permission::OffersWrite)?;
    let input = normalize(input);
    validate_new_offer(&input, now().date_naive())?;
    let t = now();
    let offer = with_terms(
        Offer {
            id: new_id(),
            organization_id: actor.organization_id,
            worker_id: None,
            candidate_first_name: String::new(),
            candidate_last_name: String::new(),
            candidate_email: String::new(),
            worker_type: input.worker_type,
            flsa_status: None,
            contractor_entity: None,
            business_name: None,
            legal_employer_id: input.legal_employer_id,
            home_location_id: None,
            department_id: None,
            manager_id: None,
            template_id: input.template_id,
            role_ids: Vec::new(),
            pay_lines: Vec::new(),
            start_date: input.start_date,
            expires_on: input.expires_on,
            custom_clauses: None,
            status: OfferStatus::Draft,
            sent_at: None,
            responded_at: None,
            signature_id: None,
            document_id: None,
            decline_reason: None,
            letter_sha256: None,
            created_by: actor.user_id,
            created_at: t,
            updated_at: t,
        },
        input.clone(),
    );
    let s = Stored {
        offer,
        letter_html: None,
        token_hash: None,
    };
    let mut tx = store.begin().await?;
    check_refs(&mut tx, actor.organization_id, &input, false).await?;
    insert(&mut tx, &s).await?;
    audit::record(
        &mut tx,
        actor,
        "create",
        ENTITY,
        s.offer.id,
        None::<&()>,
        Some(&s.offer),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(s.offer)
}

/// Changes a draft offer. Anything else is a Conflict.
pub async fn update_offer(
    store: &Store,
    actor: &Actor,
    id: Uuid,
    input: UpdateOffer,
) -> Result<Offer> {
    actor.require(Permission::OffersWrite)?;
    let mut tx = store.begin().await?;
    let before = fetch(&mut tx, actor.organization_id, id).await?;
    if before.offer.status != OfferStatus::Draft {
        return Err(Error::Conflict("only a draft offer can be changed".into()));
    }
    let terms = normalize(apply(new_from(&before.offer), input));
    validate_new_offer(&terms, now().date_naive())?;
    check_refs(&mut tx, actor.organization_id, &terms, false).await?;
    let mut after = before.clone();
    after.offer = with_terms(before.offer.clone(), terms);
    after.offer.updated_at = now();
    write(&mut tx, &after).await?;
    audit::record(
        &mut tx,
        actor,
        "update",
        ENTITY,
        id,
        Some(&before.offer),
        Some(&after.offer),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(after.offer)
}

/// One offer.
pub async fn get_offer(store: &Store, actor: &Actor, id: Uuid) -> Result<Offer> {
    actor.require(Permission::OffersRead)?;
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    Ok(fetch(&mut conn, actor.organization_id, id).await?.offer)
}

/// Offers, oldest first, optionally only one status.
pub async fn list_offers(
    store: &Store,
    actor: &Actor,
    status: Option<OfferStatus>,
) -> Result<Vec<Offer>> {
    actor.require(Permission::OffersRead)?;
    let status = status.map(OfferStatus::as_str);
    let rows = sqlx::query_as::<_, Row>(sqlx::AssertSqlSafe(format!(
        "SELECT {COLS} FROM offers WHERE organization_id = ? AND (? IS NULL OR status = ?)
         ORDER BY created_at, id"
    )))
    .bind(actor.organization_id)
    .bind(status)
    .bind(status)
    .fetch_all(&store.pool)
    .await
    .map_err(db_err)?;
    rows.into_iter()
        .map(|r| into_stored(r).map(|s| s.offer))
        .collect()
}

/// The letter as an HTML page. Once sent, the frozen letter; before that, rendered from the current
/// terms and template.
pub async fn preview_letter(store: &Store, actor: &Actor, id: Uuid) -> Result<String> {
    actor.require(Permission::OffersRead)?;
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    let s = fetch(&mut conn, actor.organization_id, id).await?;
    if let Some(html) = s.letter_html {
        return Ok(html);
    }
    let n = new_from(&s.offer);
    let (_, body, _) = template(&mut conn, actor.organization_id, n.template_id)
        .await?
        .ok_or(Error::NotFound("template"))?;
    render_letter(
        &mut conn,
        actor.organization_id,
        &n,
        &body,
        now().date_naive(),
    )
    .await
}

/// Warnings for the offer's pay terms (minimum wage, overtime, contractor on salary). Never blocks.
pub async fn offer_warnings(store: &Store, actor: &Actor, id: Uuid) -> Result<Vec<Warning>> {
    actor.require(Permission::OffersRead)?;
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    let o = fetch(&mut conn, actor.organization_id, id).await?.offer;
    let state = match o.home_location_id {
        Some(loc) => sqlx::query_scalar::<_, String>(
            "SELECT address_state FROM work_locations WHERE organization_id = ? AND id = ?",
        )
        .bind(actor.organization_id)
        .bind(loc)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db_err)?
        .unwrap_or_else(|| "FL".into()),
        None => "FL".into(),
    };
    Ok(warnings(
        o.worker_type,
        o.flsa_status,
        &o.pay_lines,
        &state,
        o.start_date,
    ))
}

/// Sends a draft: freezes the letter, creates the one-time link and emails it to the candidate.
/// Re-validates the terms and requires every reference and the template to be active.
pub async fn send_offer(store: &Store, actor: &Actor, id: Uuid) -> Result<Offer> {
    actor.require(Permission::OffersWrite)?;
    let today = now().date_naive();
    let org = actor.organization_id;
    let mut tx = store.begin().await?;
    let before = fetch(&mut tx, org, id).await?;
    if before.offer.status != OfferStatus::Draft {
        return Err(Error::Conflict("only a draft offer can be sent".into()));
    }
    let n = new_from(&before.offer);
    validate_new_offer(&n, today)?;
    check_refs(&mut tx, org, &n, true).await?;
    let (_, body, _) = template(&mut tx, org, n.template_id)
        .await?
        .ok_or(Error::NotFound("template"))?;
    let letter = render_letter(&mut tx, org, &n, &body, today).await?;
    let (token, token_hash) = new_link_token();
    let t = now();
    let mut after = before.clone();
    after.offer.status = OfferStatus::Sent;
    after.offer.sent_at = Some(t);
    after.offer.letter_sha256 = Some(sha256_hex(letter.as_bytes()));
    after.offer.updated_at = t;
    after.letter_html = Some(letter);
    after.token_hash = Some(token_hash);
    write(&mut tx, &after).await?;

    let company = org_name(&mut tx, org).await?;
    notify(
        &mut tx,
        NewNotification {
            organization_id: org,
            user_id: None,
            email_to: Some(after.offer.candidate_email.clone()),
            kind: "offer_sent".into(),
            title: format!("Your offer from {company}"),
            body: format!(
                "{company} has sent you an offer. Review it and respond with the link below. \
                 The link expires on {}.",
                date_text(after.offer.expires_on)
            ),
            link: Some(format!("{}/o/{token}", public_url())),
        },
    )
    .await?;
    audit::record(
        &mut tx,
        actor,
        "send",
        ENTITY,
        id,
        Some(&before.offer),
        Some(&after.offer),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(after.offer)
}

/// Withdraws a draft or sent offer. The link stops working. The reason is kept in the audit log.
pub async fn void_offer(store: &Store, actor: &Actor, id: Uuid, reason: String) -> Result<Offer> {
    actor.require(Permission::OffersWrite)?;
    let mut v = Validator::new();
    v.required("reason", &reason, MAX_REASON);
    v.finish()?;
    let reason = reason.trim().to_string();
    let mut tx = store.begin().await?;
    let before = fetch(&mut tx, actor.organization_id, id).await?;
    if !matches!(before.offer.status, OfferStatus::Draft | OfferStatus::Sent) {
        return Err(Error::Conflict(
            "only a draft or sent offer can be voided".into(),
        ));
    }
    let mut after = before.clone();
    after.offer.status = OfferStatus::Void;
    after.offer.updated_at = now();
    write(&mut tx, &after).await?;
    audit::record(
        &mut tx,
        actor,
        "void",
        ENTITY,
        id,
        Some(&before.offer),
        Some(&json!({ "offer": &after.offer, "reason": reason })),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(after.offer)
}

/// What the candidate sees before deciding. No actor: the link token is the credential.
pub async fn public_view(store: &Store, token: &str) -> Result<PublicOffer> {
    let today = now().date_naive();
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    let s = find_open_by_token(&mut conn, token, today).await?;
    let organization_name = org_name(&mut conn, s.offer.organization_id).await?;
    Ok(PublicOffer {
        organization_name,
        candidate_name: full_name(&s.offer),
        worker_type: s.offer.worker_type,
        start_date: s.offer.start_date,
        expires_on: s.offer.expires_on,
        letter_html: s.letter_html.unwrap_or_default(),
        consent_text: CONSENT_TEXT.to_string(),
    })
}

/// Maps an offer's accepted terms onto a candidate worker record.
fn new_worker(o: &Offer) -> NewWorker {
    NewWorker {
        legal_first_name: o.candidate_first_name.clone(),
        legal_middle_name: None,
        legal_last_name: o.candidate_last_name.clone(),
        preferred_name: None,
        email: Some(o.candidate_email.clone()),
        phone: None,
        address: None,
        custom_fields: serde_json::Map::new(),
        worker_type: o.worker_type,
        status: WorkerStatus::Candidate,
        legal_employer_id: o.legal_employer_id,
        home_location_id: o.home_location_id,
        department_id: o.department_id,
        manager_id: o.manager_id,
        flsa_status: o.flsa_status,
        contractor_entity: o.contractor_entity,
        business_name: o.business_name.clone(),
        start_date: Some(o.start_date),
        end_date: None,
    }
}

/// The candidate accepts with a typed name. One transaction creates the worker, the signed letter,
/// the compensation agreement, the approved hire action, the onboarding checklist and the invite.
/// A wrong name or a missing consent is a validation error and nothing is written.
pub async fn public_accept(
    store: &Store,
    token: &str,
    sign: SignInput,
    client: (String, String),
) -> Result<AcceptResult> {
    let today = now().date_naive();
    let mut tx = store.begin().await?;
    let before = find_open_by_token(&mut tx, token, today).await?;
    let o = before.offer.clone();
    let org = o.organization_id;
    let name = full_name(&o);
    validate_sign(&sign, &name)?;
    let letter = before
        .letter_html
        .clone()
        .ok_or_else(|| Error::Internal("sent offer has no frozen letter".into()))?;
    let actor = Actor::system(org);

    let worker = workers::create_worker_in_tx(&mut tx, &actor, new_worker(&o)).await?;
    let sig = record_signature_in_tx(
        &mut tx,
        &actor,
        SignatureRecord {
            organization_id: org,
            subject_type: "offer",
            subject_id: o.id,
            signer_user_id: None,
            signer_name: name.clone(),
            signer_email: Some(o.candidate_email.clone()),
            input: sign,
            ip: client.0,
            user_agent: client.1,
            document_title: format!("Offer letter for {name}"),
            document: letter.clone().into_bytes(),
        },
    )
    .await?;

    // The signed copy is the letter with the certificate of signature added before the closing body tag.
    let signed_page = letter.replacen(
        "</body>",
        &format!("{}\n</body>", certificate_html(&sig)),
        1,
    );
    let category = match o.worker_type {
        WorkerType::Employee => DocumentCategory::OfferLetter,
        WorkerType::Contractor => DocumentCategory::ContractorAgreement,
    };
    let doc = documents::store_document_in_tx(
        store,
        &mut tx,
        &actor,
        Some(worker.id),
        category,
        &format!("Signed offer for {name}"),
        "offer-letter.html",
        "text/html",
        signed_page.as_bytes(),
        Some(sig.id),
    )
    .await?;

    agreements::create_agreement_in_tx(
        &mut tx,
        &actor,
        worker.id,
        NewAgreement {
            effective_date: o.start_date,
            lines: o.pay_lines.clone(),
            notes: None,
        },
        Some(o.id),
    )
    .await?;
    personnel_actions::insert_action_in_tx(
        &mut tx,
        &actor,
        NewPersonnelAction {
            worker_id: worker.id,
            action_type: ActionType::Hire,
            effective_date: o.start_date,
            reason_code: "offer_accepted".into(),
            notes: None,
            change: EmploymentChange {
                status: Some(WorkerStatus::Active),
                start_date: Some(Some(o.start_date)),
                ..Default::default()
            },
        },
        ActionStatus::Approved,
    )
    .await?;
    onboarding::generate_checklist_in_tx(store, &mut tx, &actor, worker.id, o.start_date).await?;
    accounts::create_invite_in_tx(&mut tx, &actor, worker.id).await?;

    let t = now();
    let mut after = before.clone();
    after.offer.status = OfferStatus::Accepted;
    after.offer.worker_id = Some(worker.id);
    after.offer.signature_id = Some(sig.id);
    after.offer.document_id = Some(doc.id);
    after.offer.responded_at = Some(t);
    after.offer.updated_at = t;
    write(&mut tx, &after).await?;
    audit::record(
        &mut tx,
        &actor,
        "accept",
        ENTITY,
        o.id,
        Some(&before.offer),
        Some(&after.offer),
    )
    .await?;
    notify_permission_holders(
        &mut tx,
        org,
        Permission::OffersWrite,
        "offer_accepted",
        "Offer accepted",
        &format!("{name} accepted the offer"),
        Some(&format!("/offers/{}", o.id)),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(AcceptResult {
        signature_id: sig.id,
        document_id: doc.id,
    })
}

/// The candidate declines, optionally with a reason. Notifies the people who can send offers.
pub async fn public_decline(store: &Store, token: &str, reason: Option<String>) -> Result<()> {
    let reason = reason
        .map(|r| r.trim().to_string())
        .filter(|r| !r.is_empty());
    let mut v = Validator::new();
    v.optional("reason", reason.as_deref(), MAX_REASON);
    v.finish()?;
    let today = now().date_naive();
    let mut tx = store.begin().await?;
    let before = find_open_by_token(&mut tx, token, today).await?;
    let org = before.offer.organization_id;
    let name = full_name(&before.offer);
    let actor = Actor::system(org);
    let t = now();
    let mut after = before.clone();
    after.offer.status = OfferStatus::Declined;
    after.offer.decline_reason = reason;
    after.offer.responded_at = Some(t);
    after.offer.updated_at = t;
    write(&mut tx, &after).await?;
    audit::record(
        &mut tx,
        &actor,
        "decline",
        ENTITY,
        before.offer.id,
        Some(&before.offer),
        Some(&after.offer),
    )
    .await?;
    notify_permission_holders(
        &mut tx,
        org,
        Permission::OffersWrite,
        "offer_declined",
        "Offer declined",
        &format!("{name} declined the offer"),
        Some(&format!("/offers/{}", before.offer.id)),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(())
}

/// Marks sent offers whose expiry date is before `today` as expired. Runs as the system.
/// Returns how many offers changed.
pub async fn expire_offers(
    store: &Store,
    organization_id: Uuid,
    today: NaiveDate,
) -> Result<usize> {
    let actor = Actor::system(organization_id);
    let mut tx = store.begin().await?;
    let rows = sqlx::query_as::<_, Row>(sqlx::AssertSqlSafe(format!(
        "SELECT {COLS} FROM offers WHERE organization_id = ? AND status = 'sent'"
    )))
    .bind(organization_id)
    .fetch_all(&mut *tx)
    .await
    .map_err(db_err)?;
    let mut expired = 0;
    for row in rows {
        let before = into_stored(row)?;
        if before.offer.expires_on >= today {
            continue;
        }
        let mut after = before.clone();
        after.offer.status = OfferStatus::Expired;
        after.offer.updated_at = now();
        write(&mut tx, &after).await?;
        audit::record(
            &mut tx,
            &actor,
            "expire",
            ENTITY,
            before.offer.id,
            Some(&before.offer),
            Some(&after.offer),
        )
        .await?;
        expired += 1;
    }
    tx.commit().await.map_err(db_err)?;
    Ok(expired)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::organization::{create_legal_employer, create_work_location};
    use crate::roles::create_job_role;
    use crate::templates::{create_template, update_template};
    use crate::testing::{actor_with, setup};
    use crate::workers::get_worker;
    use hrms_core::agreements::{PayBasis, PayLineInput};
    use hrms_core::auth::AccessRole;
    use hrms_core::money::Cents;
    use hrms_core::organization::{Address, NewLegalEmployer, NewWorkLocation};
    use hrms_core::roles::PayBasis as RolePayBasis;
    use hrms_core::roles::{NewJobRole, WorkerEligibility};
    use hrms_core::templates::{NewTemplate, UpdateTemplate};

    struct Fixture {
        employer: Uuid,
        location: Uuid,
        role: Uuid,
        letter_template: Uuid,
        contract_template: Uuid,
    }

    fn address() -> Address {
        Address {
            line1: "1 Main St".into(),
            line2: None,
            city: "Orlando".into(),
            state: "FL".into(),
            postal_code: "32801".into(),
        }
    }

    async fn fixture(store: &Store, owner: &Actor) -> Fixture {
        let employer = create_legal_employer(
            store,
            owner,
            NewLegalEmployer {
                name: "Studio LLC".into(),
                ein: None,
                address: address(),
            },
        )
        .await
        .unwrap()
        .id;
        let location = create_work_location(
            store,
            owner,
            NewWorkLocation {
                legal_employer_id: employer,
                name: "HQ".into(),
                address: address(),
                time_zone: "America/New_York".into(),
            },
        )
        .await
        .unwrap()
        .id;
        let role = create_job_role(
            store,
            owner,
            NewJobRole {
                name: "Photographer".into(),
                description: None,
                default_pay_basis: RolePayBasis::Hourly,
                default_rate: None,
                eligibility: WorkerEligibility::Both,
                workers_comp_code: None,
                eeo1_category: None,
                flsa_exempt_eligible: None,
            },
        )
        .await
        .unwrap()
        .id;
        let letter_template = create_template(
            store,
            owner,
            NewTemplate {
                kind: TemplateKind::OfferLetter,
                name: "Standard".into(),
                body: "# Offer of employment\n\nDear {{ candidate.full_name }},\n\nWe offer you the role of {{ offer.roles }} starting {{ offer.start_date }}.\n\n{{ offer.pay_terms_html }}\n\n{{ offer.custom_clauses_html }}".into(),
            },
        )
        .await
        .unwrap()
        .id;
        let contract_template = create_template(
            store,
            owner,
            NewTemplate {
                kind: TemplateKind::ContractorAgreement,
                name: "Contract".into(),
                body: "Contract for {{ candidate.full_name }}".into(),
            },
        )
        .await
        .unwrap()
        .id;
        Fixture {
            employer,
            location,
            role,
            letter_template,
            contract_template,
        }
    }

    fn today() -> NaiveDate {
        now().date_naive()
    }

    fn hourly(amount: i64) -> PayLineInput {
        PayLineInput {
            role_id: None,
            basis: PayBasis::Hourly,
            amount: Cents(amount),
            unit_label: None,
            commission_bps: None,
            commission_base: None,
            draw: None,
            overtime_eligible: false,
            description: Some("Shoots".into()),
        }
    }

    fn sample(f: &Fixture) -> NewOffer {
        NewOffer {
            candidate_first_name: " Ada ".into(),
            candidate_last_name: "Lovelace".into(),
            candidate_email: "Ada@Example.com".into(),
            worker_type: WorkerType::Employee,
            flsa_status: Some(FlsaStatus::NonExempt),
            contractor_entity: None,
            business_name: None,
            legal_employer_id: f.employer,
            home_location_id: Some(f.location),
            department_id: None,
            manager_id: None,
            template_id: f.letter_template,
            role_ids: vec![f.role],
            pay_lines: vec![PayLineInput {
                role_id: Some(f.role),
                ..hourly(2500)
            }],
            start_date: today() + chrono::Days::new(30),
            expires_on: today() + chrono::Days::new(20),
            custom_clauses: Some("Relocation: none.".into()),
        }
    }

    /// The one-time link from the most recent offer email to `to`.
    async fn link_token(store: &Store, to: &str) -> String {
        let body: String = sqlx::query_scalar(
            "SELECT body FROM email_outbox WHERE to_address = ? ORDER BY created_at DESC, id DESC",
        )
        .bind(to)
        .fetch_one(&store.pool)
        .await
        .unwrap();
        let start = body.find("/o/").expect("link in email") + 3;
        body[start..start + 64].to_string()
    }

    async fn count(store: &Store, sql: &str) -> i64 {
        sqlx::query_scalar(sqlx::AssertSqlSafe(sql.to_string()))
            .fetch_one(&store.pool)
            .await
            .unwrap()
    }

    fn sign(name: &str) -> SignInput {
        SignInput {
            typed_name: name.into(),
            consent: true,
        }
    }

    #[tokio::test]
    async fn draft_can_be_created_read_and_updated_but_not_once_sent() {
        let (store, owner) = setup().await;
        let f = fixture(&store, &owner).await;
        let o = create_offer(&store, &owner, sample(&f)).await.unwrap();
        assert_eq!(o.status, OfferStatus::Draft);
        assert_eq!(o.candidate_first_name, "Ada", "names are trimmed");
        assert_eq!(
            o.candidate_email, "ada@example.com",
            "emails are lowercased"
        );
        assert_eq!(get_offer(&store, &owner, o.id).await.unwrap(), o);
        assert_eq!(
            list_offers(&store, &owner, Some(OfferStatus::Draft))
                .await
                .unwrap()
                .len(),
            1
        );

        let u = update_offer(
            &store,
            &owner,
            o.id,
            UpdateOffer {
                custom_clauses: Some(None),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(u.custom_clauses, None);

        let letter = preview_letter(&store, &owner, o.id).await.unwrap();
        assert!(letter.contains("Dear Ada Lovelace"));
        assert!(letter.contains("Photographer"));
        assert!(letter.contains("$25.00 per hour"));

        send_offer(&store, &owner, o.id).await.unwrap();
        let err = update_offer(&store, &owner, o.id, UpdateOffer::default())
            .await
            .unwrap_err();
        assert!(matches!(err, Error::Conflict(_)), "{err:?}");
    }

    #[tokio::test]
    async fn invalid_terms_and_bad_references_are_rejected_without_writing() {
        let (store, owner) = setup().await;
        let f = fixture(&store, &owner).await;
        let mut bad = sample(&f);
        bad.role_ids.clear();
        assert!(matches!(
            create_offer(&store, &owner, bad).await,
            Err(Error::Validation(_))
        ));
        let mut missing = sample(&f);
        missing.legal_employer_id = Uuid::from_u128(99);
        let Err(Error::Validation(errs)) = create_offer(&store, &owner, missing).await else {
            panic!("missing employer must fail")
        };
        assert_eq!(errs[0].field, "legal_employer_id");
        assert_eq!(count(&store, "SELECT COUNT(*) FROM offers").await, 0);
    }

    #[tokio::test]
    async fn contractor_offer_needs_a_contractor_template() {
        let (store, owner) = setup().await;
        let f = fixture(&store, &owner).await;
        let mut c = sample(&f);
        c.worker_type = WorkerType::Contractor;
        c.flsa_status = None;
        c.contractor_entity = Some(ContractorEntity::Individual);
        let Err(Error::Validation(errs)) = create_offer(&store, &owner, c.clone()).await else {
            panic!("offer_letter template for a contractor must fail")
        };
        assert_eq!(errs[0].field, "template_id");
        c.template_id = f.contract_template;
        assert!(create_offer(&store, &owner, c).await.is_ok());
    }

    #[tokio::test]
    async fn send_emails_the_link_and_public_view_shows_the_frozen_letter() {
        let (store, owner) = setup().await;
        let f = fixture(&store, &owner).await;
        let o = create_offer(&store, &owner, sample(&f)).await.unwrap();
        let sent = send_offer(&store, &owner, o.id).await.unwrap();
        assert_eq!(sent.status, OfferStatus::Sent);
        assert!(sent.sent_at.is_some());
        assert_eq!(sent.letter_sha256.as_deref().map(str::len), Some(64));

        let token = link_token(&store, "ada@example.com").await;
        let view = public_view(&store, &token).await.unwrap();
        assert_eq!(view.candidate_name, "Ada Lovelace");
        assert_eq!(view.organization_name, "Test Org");
        assert_eq!(view.consent_text, CONSENT_TEXT);
        assert!(view.letter_html.contains("Dear Ada Lovelace"));

        // Changing the template afterwards does not change the sent letter.
        update_template(
            &store,
            &owner,
            f.letter_template,
            UpdateTemplate {
                body: Some("Completely different text".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(
            public_view(&store, &token).await.unwrap().letter_html,
            view.letter_html
        );
    }

    #[tokio::test]
    async fn accept_creates_the_worker_agreement_hire_document_checklist_and_invite() {
        let (store, owner) = setup().await;
        let f = fixture(&store, &owner).await;
        let o = create_offer(&store, &owner, sample(&f)).await.unwrap();
        send_offer(&store, &owner, o.id).await.unwrap();
        let token = link_token(&store, "ada@example.com").await;

        let result = public_accept(
            &store,
            &token,
            sign("ada lovelace"),
            ("203.0.113.5".into(), "test-agent".into()),
        )
        .await
        .unwrap();

        let accepted = get_offer(&store, &owner, o.id).await.unwrap();
        assert_eq!(accepted.status, OfferStatus::Accepted);
        assert_eq!(accepted.signature_id, Some(result.signature_id));
        assert_eq!(accepted.document_id, Some(result.document_id));
        let worker_id = accepted.worker_id.expect("worker created");

        let worker = get_worker(&store, &owner, worker_id).await.unwrap();
        assert_eq!(worker.status, WorkerStatus::Candidate);
        assert_eq!(worker.email.as_deref(), Some("ada@example.com"));

        let (actions, total) = personnel_actions::list_actions(
            &store,
            &owner,
            Some(worker_id),
            None,
            crate::db::Page {
                limit: 10,
                offset: 0,
            },
        )
        .await
        .unwrap();
        assert_eq!(total, 1);
        assert_eq!(actions[0].action_type, ActionType::Hire);
        assert_eq!(actions[0].status, ActionStatus::Approved);
        assert_eq!(actions[0].effective_date, o.start_date);

        let agreements = agreements::list_agreements(&store, &owner, worker_id)
            .await
            .unwrap();
        assert_eq!(agreements.len(), 1);
        assert_eq!(agreements[0].version, 1);
        assert_eq!(agreements[0].source_offer_id, Some(o.id));
        assert_eq!(agreements[0].lines.len(), 1);
        assert_eq!(agreements[0].lines[0].amount, Cents(2500));

        let (doc, bytes) = documents::read_content(&store, &owner, result.document_id)
            .await
            .unwrap();
        assert_eq!(doc.signature_id, Some(result.signature_id));
        let text = String::from_utf8(bytes).unwrap();
        assert!(text.contains("Certificate of signature"));
        assert!(text.contains(&result.signature_id.to_string()));
        assert!(text.contains("Dear Ada Lovelace"));

        assert!(
            onboarding::get_checklist(&store, &owner, worker_id)
                .await
                .unwrap()
                .is_some()
        );
        assert_eq!(
            count(
                &store,
                "SELECT COUNT(*) FROM email_outbox WHERE to_address = 'ada@example.com'"
            )
            .await,
            2,
            "the offer email and the account invite"
        );
        assert_eq!(
            count(
                &store,
                "SELECT COUNT(*) FROM notifications WHERE kind = 'offer_accepted'"
            )
            .await,
            1,
            "the offer writers are told"
        );

        // Accepting again, or viewing, is not found.
        assert!(matches!(
            public_accept(
                &store,
                &token,
                sign("Ada Lovelace"),
                ("x".into(), "y".into())
            )
            .await,
            Err(Error::NotFound(_))
        ));
        assert!(matches!(
            public_view(&store, &token).await,
            Err(Error::NotFound(_))
        ));
    }

    #[tokio::test]
    async fn wrong_typed_name_is_rejected_and_creates_nothing() {
        let (store, owner) = setup().await;
        let f = fixture(&store, &owner).await;
        let o = create_offer(&store, &owner, sample(&f)).await.unwrap();
        send_offer(&store, &owner, o.id).await.unwrap();
        let token = link_token(&store, "ada@example.com").await;

        let err = public_accept(
            &store,
            &token,
            sign("Grace Hopper"),
            ("x".into(), "y".into()),
        )
        .await
        .unwrap_err();
        assert!(matches!(err, Error::Validation(_)), "{err:?}");
        let no_consent = SignInput {
            typed_name: "Ada Lovelace".into(),
            consent: false,
        };
        assert!(matches!(
            public_accept(&store, &token, no_consent, ("x".into(), "y".into())).await,
            Err(Error::Validation(_))
        ));

        assert_eq!(count(&store, "SELECT COUNT(*) FROM workers").await, 0);
        assert_eq!(count(&store, "SELECT COUNT(*) FROM signatures").await, 0);
        assert_eq!(count(&store, "SELECT COUNT(*) FROM documents").await, 0);
        assert_eq!(
            get_offer(&store, &owner, o.id).await.unwrap().status,
            OfferStatus::Sent
        );
    }

    #[tokio::test]
    async fn decline_records_the_reason_and_closes_the_link() {
        let (store, owner) = setup().await;
        let f = fixture(&store, &owner).await;
        let o = create_offer(&store, &owner, sample(&f)).await.unwrap();
        send_offer(&store, &owner, o.id).await.unwrap();
        let token = link_token(&store, "ada@example.com").await;

        public_decline(&store, &token, Some("  Took another job  ".into()))
            .await
            .unwrap();
        let declined = get_offer(&store, &owner, o.id).await.unwrap();
        assert_eq!(declined.status, OfferStatus::Declined);
        assert_eq!(declined.decline_reason.as_deref(), Some("Took another job"));
        assert!(declined.responded_at.is_some());
        assert!(matches!(
            public_view(&store, &token).await,
            Err(Error::NotFound(_))
        ));
        assert_eq!(count(&store, "SELECT COUNT(*) FROM workers").await, 0);
    }

    #[tokio::test]
    async fn expired_offers_are_not_found_and_expire_offers_marks_them() {
        let (store, owner) = setup().await;
        let f = fixture(&store, &owner).await;
        let o = create_offer(&store, &owner, sample(&f)).await.unwrap();
        send_offer(&store, &owner, o.id).await.unwrap();
        let token = link_token(&store, "ada@example.com").await;

        // Nothing is past its date yet.
        assert_eq!(
            expire_offers(&store, owner.organization_id, today())
                .await
                .unwrap(),
            0
        );
        let later = o.expires_on + chrono::Days::new(1);
        assert_eq!(
            expire_offers(&store, owner.organization_id, later)
                .await
                .unwrap(),
            1
        );
        assert_eq!(
            get_offer(&store, &owner, o.id).await.unwrap().status,
            OfferStatus::Expired
        );
        assert!(matches!(
            public_view(&store, &token).await,
            Err(Error::NotFound(_))
        ));
    }

    #[tokio::test]
    async fn void_stops_the_link() {
        let (store, owner) = setup().await;
        let f = fixture(&store, &owner).await;
        let o = create_offer(&store, &owner, sample(&f)).await.unwrap();
        send_offer(&store, &owner, o.id).await.unwrap();
        let token = link_token(&store, "ada@example.com").await;

        let voided = void_offer(&store, &owner, o.id, "Role filled".into())
            .await
            .unwrap();
        assert_eq!(voided.status, OfferStatus::Void);
        assert!(matches!(
            public_view(&store, &token).await,
            Err(Error::NotFound(_))
        ));
        assert!(matches!(
            void_offer(&store, &owner, o.id, "again".into()).await,
            Err(Error::Conflict(_))
        ));
    }

    #[tokio::test]
    async fn send_refuses_an_inactive_template() {
        let (store, owner) = setup().await;
        let f = fixture(&store, &owner).await;
        let o = create_offer(&store, &owner, sample(&f)).await.unwrap();
        update_template(
            &store,
            &owner,
            f.letter_template,
            UpdateTemplate {
                active: Some(false),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let Err(Error::Validation(errs)) = send_offer(&store, &owner, o.id).await else {
            panic!("inactive template must block sending")
        };
        assert_eq!(errs[0].field, "template_id");
        assert_eq!(
            get_offer(&store, &owner, o.id).await.unwrap().status,
            OfferStatus::Draft
        );
    }

    #[tokio::test]
    async fn permissions_and_organization_isolation() {
        let (store, owner) = setup().await;
        let f = fixture(&store, &owner).await;
        let manager = actor_with(&store, &owner, &[AccessRole::Manager]).await;
        assert!(matches!(
            create_offer(&store, &manager, sample(&f)).await,
            Err(Error::Forbidden(_))
        ));
        let o = create_offer(&store, &owner, sample(&f)).await.unwrap();
        assert!(matches!(
            get_offer(&store, &manager, o.id).await,
            Err(Error::Forbidden(_))
        ));
        let other = Actor {
            organization_id: new_id(),
            ..owner.clone()
        };
        assert!(matches!(
            get_offer(&store, &other, o.id).await,
            Err(Error::NotFound(_))
        ));
        assert!(list_offers(&store, &other, None).await.unwrap().is_empty());
    }
}
