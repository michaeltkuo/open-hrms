//! Offers (PRD §6.4, v0.2 WP-210): a draft letter to a candidate, sent by link, accepted with an
//! e-signature. Accepting creates the worker, the compensation agreement, the approved hire action,
//! the signed letter and the onboarding checklist (see `hrms_store::offers`).
//!
//! Rules here are pure: validation and the pay-terms table. No I/O.
use std::collections::BTreeMap;

use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::agreements::{NewAgreement, PayBasis, PayLineInput, validate_new_agreement};
use crate::serde_util::{double_option, trimmed_double_opt, trimmed_opt};
use crate::signatures::html_escape;
use crate::validate::{Validator, looks_like_email};
use crate::workers::{ContractorEntity, FlsaStatus, WorkerType};
use crate::{Error, FieldError, Result};

/// Longest custom clause text, in characters.
pub const MAX_CUSTOM_CLAUSES: usize = 10_000;
/// Longest gap between the start date and the expiry date, in days.
pub const MAX_DAYS_TO_EXPIRY: i64 = 60;
/// Most job roles an offer may name.
pub const MAX_ROLES: usize = 10;
/// Longest reason given for a void or a decline, in characters.
pub const MAX_REASON: usize = 1000;

/// Where an offer is in its life. Stored as TEXT with a CHECK constraint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OfferStatus {
    /// Being written. Can change and can be sent or voided.
    Draft,
    /// Sent to the candidate. Can be accepted, declined, expired or voided.
    Sent,
    /// The candidate signed. A worker now exists.
    Accepted,
    /// The candidate declined.
    Declined,
    /// The expiry date passed before a response.
    Expired,
    /// Withdrawn by the company. The link no longer works.
    Void,
}

impl OfferStatus {
    /// The snake_case name stored in the database.
    pub fn as_str(self) -> &'static str {
        match self {
            OfferStatus::Draft => "draft",
            OfferStatus::Sent => "sent",
            OfferStatus::Accepted => "accepted",
            OfferStatus::Declined => "declined",
            OfferStatus::Expired => "expired",
            OfferStatus::Void => "void",
        }
    }

    /// Parses the database name. Unknown names give `None`.
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "draft" => OfferStatus::Draft,
            "sent" => OfferStatus::Sent,
            "accepted" => OfferStatus::Accepted,
            "declined" => OfferStatus::Declined,
            "expired" => OfferStatus::Expired,
            "void" => OfferStatus::Void,
            _ => return None,
        })
    }
}

/// Input for `create_offer`. Unknown fields are rejected.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewOffer {
    pub candidate_first_name: String,
    pub candidate_last_name: String,
    pub candidate_email: String,
    pub worker_type: WorkerType,
    #[serde(default)]
    pub flsa_status: Option<FlsaStatus>,
    #[serde(default)]
    pub contractor_entity: Option<ContractorEntity>,
    #[serde(default, deserialize_with = "trimmed_opt")]
    pub business_name: Option<String>,
    pub legal_employer_id: Uuid,
    #[serde(default)]
    pub home_location_id: Option<Uuid>,
    #[serde(default)]
    pub department_id: Option<Uuid>,
    #[serde(default)]
    pub manager_id: Option<Uuid>,
    pub template_id: Uuid,
    #[serde(default)]
    pub role_ids: Vec<Uuid>,
    #[serde(default)]
    pub pay_lines: Vec<PayLineInput>,
    pub start_date: NaiveDate,
    pub expires_on: NaiveDate,
    #[serde(default, deserialize_with = "trimmed_opt")]
    pub custom_clauses: Option<String>,
}

/// Input for `update_offer`. Absent fields are left alone; nullable fields use `Option<Option<T>>`
/// (`null` clears). Only drafts can be changed.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateOffer {
    pub candidate_first_name: Option<String>,
    pub candidate_last_name: Option<String>,
    pub candidate_email: Option<String>,
    pub worker_type: Option<WorkerType>,
    #[serde(default, deserialize_with = "double_option")]
    pub flsa_status: Option<Option<FlsaStatus>>,
    #[serde(default, deserialize_with = "double_option")]
    pub contractor_entity: Option<Option<ContractorEntity>>,
    #[serde(default, deserialize_with = "trimmed_double_opt")]
    pub business_name: Option<Option<String>>,
    pub legal_employer_id: Option<Uuid>,
    #[serde(default, deserialize_with = "double_option")]
    pub home_location_id: Option<Option<Uuid>>,
    #[serde(default, deserialize_with = "double_option")]
    pub department_id: Option<Option<Uuid>>,
    #[serde(default, deserialize_with = "double_option")]
    pub manager_id: Option<Option<Uuid>>,
    pub template_id: Option<Uuid>,
    pub role_ids: Option<Vec<Uuid>>,
    pub pay_lines: Option<Vec<PayLineInput>>,
    pub start_date: Option<NaiveDate>,
    pub expires_on: Option<NaiveDate>,
    #[serde(default, deserialize_with = "trimmed_double_opt")]
    pub custom_clauses: Option<Option<String>>,
}

/// A stored offer. Never includes the letter HTML or the link token hash.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Offer {
    pub id: Uuid,
    pub organization_id: Uuid,
    /// The worker created on acceptance.
    pub worker_id: Option<Uuid>,
    pub candidate_first_name: String,
    pub candidate_last_name: String,
    pub candidate_email: String,
    pub worker_type: WorkerType,
    pub flsa_status: Option<FlsaStatus>,
    pub contractor_entity: Option<ContractorEntity>,
    pub business_name: Option<String>,
    pub legal_employer_id: Uuid,
    pub home_location_id: Option<Uuid>,
    pub department_id: Option<Uuid>,
    pub manager_id: Option<Uuid>,
    pub template_id: Uuid,
    pub role_ids: Vec<Uuid>,
    pub pay_lines: Vec<PayLineInput>,
    pub start_date: NaiveDate,
    pub expires_on: NaiveDate,
    pub custom_clauses: Option<String>,
    pub status: OfferStatus,
    pub sent_at: Option<DateTime<Utc>>,
    pub responded_at: Option<DateTime<Utc>>,
    pub signature_id: Option<Uuid>,
    pub document_id: Option<Uuid>,
    pub decline_reason: Option<String>,
    /// SHA-256 (hex) of the frozen letter, set when the offer is sent.
    pub letter_sha256: Option<String>,
    pub created_by: Uuid,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// What the candidate sees on the public offer page.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PublicOffer {
    pub organization_name: String,
    pub candidate_name: String,
    pub worker_type: WorkerType,
    pub start_date: NaiveDate,
    pub expires_on: NaiveDate,
    /// The frozen letter, as sent.
    pub letter_html: String,
    pub consent_text: String,
}

/// What the candidate gets back after accepting.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AcceptResult {
    pub signature_id: Uuid,
    pub document_id: Uuid,
}

/// Checks a new offer against `today`. Field names follow the request body (`pay_lines[i].<field>`).
/// Template kind and references are checked in the store, since they need the database.
pub fn validate_new_offer(o: &NewOffer, today: NaiveDate) -> Result<()> {
    let mut v = Validator::new();
    v.required("candidate_first_name", &o.candidate_first_name, 100);
    v.required("candidate_last_name", &o.candidate_last_name, 100);
    v.check(
        looks_like_email(&o.candidate_email),
        "candidate_email",
        "must be a valid email address",
    );
    match o.worker_type {
        WorkerType::Employee => {
            v.check(
                o.flsa_status.is_some(),
                "flsa_status",
                "is required for employees",
            );
            v.check(
                o.contractor_entity.is_none(),
                "contractor_entity",
                "must be empty for employees",
            );
            v.check(
                o.business_name.is_none(),
                "business_name",
                "must be empty for employees",
            );
        }
        WorkerType::Contractor => {
            v.check(
                o.contractor_entity.is_some(),
                "contractor_entity",
                "is required for contractors",
            );
            v.check(
                o.flsa_status.is_none(),
                "flsa_status",
                "must be empty for contractors",
            );
            v.optional("business_name", o.business_name.as_deref(), 200);
        }
    }
    v.check(
        (1..=MAX_ROLES).contains(&o.role_ids.len()),
        "role_ids",
        "must name 1 to 10 job roles",
    );
    v.date("start_date", o.start_date);
    v.date("expires_on", o.expires_on);
    v.check(
        o.expires_on >= today,
        "expires_on",
        "must be today or later",
    );
    v.check(
        (o.expires_on - o.start_date).num_days() <= MAX_DAYS_TO_EXPIRY,
        "expires_on",
        "must be at most 60 days after the start date",
    );
    v.optional(
        "custom_clauses",
        o.custom_clauses.as_deref(),
        MAX_CUSTOM_CLAUSES,
    );
    v.finish()?;

    validate_new_agreement(&NewAgreement {
        effective_date: o.start_date,
        lines: o.pay_lines.clone(),
        notes: None,
    })
    .map_err(|e| match e {
        // The agreement validator names its lines `lines[i]`; this request calls them `pay_lines`.
        Error::Validation(errs) => Error::Validation(
            errs.into_iter()
                .map(|f| FieldError::new(f.field.replacen("lines[", "pay_lines[", 1), f.message))
                .collect(),
        ),
        other => other,
    })
}

/// Human label for a pay basis, as shown in the pay-terms table.
fn basis_label(b: PayBasis) -> &'static str {
    match b {
        PayBasis::Hourly => "Hourly",
        PayBasis::PerEvent => "Per event",
        PayBasis::PerShift => "Per shift",
        PayBasis::Daily => "Daily",
        PayBasis::Salary => "Salary",
        PayBasis::ProjectFee => "Project fee",
        PayBasis::PerUnit => "Per unit",
        PayBasis::Commission => "Commission",
    }
}

/// The amount column for one pay line, e.g. "$25.00 per hour".
fn amount_text(l: &PayLineInput) -> String {
    match l.basis {
        PayBasis::Hourly => format!("{} per hour", l.amount),
        PayBasis::Salary => format!("{} per year", l.amount),
        PayBasis::Daily => format!("{} per day", l.amount),
        PayBasis::PerShift => format!("{} per shift", l.amount),
        PayBasis::PerEvent => format!("{} per event", l.amount),
        PayBasis::ProjectFee => format!("{} fixed fee", l.amount),
        PayBasis::PerUnit => format!(
            "{} per {}",
            l.amount,
            l.unit_label.as_deref().unwrap_or("unit")
        ),
        PayBasis::Commission => {
            let bps = l.commission_bps.unwrap_or(0);
            format!("{}.{:02}% commission", bps / 100, bps % 100)
        }
    }
}

/// The extra details for one pay line: draw, overtime, description.
fn details_text(l: &PayLineInput) -> String {
    let mut parts = Vec::new();
    if let Some(draw) = l.draw {
        parts.push(format!("draw {draw}"));
    }
    if l.overtime_eligible {
        parts.push("overtime eligible".to_string());
    }
    if let Some(d) = &l.description {
        parts.push(d.clone());
    }
    parts.join("; ")
}

/// The pay terms as an HTML table, every value escaped. `role_names` maps role ids to names; a line
/// without a role is the default for every other role.
pub fn pay_terms_html(lines: &[PayLineInput], role_names: &BTreeMap<Uuid, String>) -> String {
    let mut rows = String::new();
    for l in lines {
        let role = l
            .role_id
            .and_then(|id| role_names.get(&id))
            .map(String::as_str)
            .unwrap_or("All other roles");
        rows.push_str(&format!(
            "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
            html_escape(role),
            html_escape(basis_label(l.basis)),
            html_escape(&amount_text(l)),
            html_escape(&details_text(l)),
        ));
    }
    format!(
        "<table class=\"pay-terms\"><thead><tr><th>Role</th><th>Pay basis</th><th>Amount</th>\
         <th>Details</th></tr></thead><tbody>{rows}</tbody></table>"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agreements::PayBasis;
    use crate::money::Cents;

    fn day(s: &str) -> NaiveDate {
        s.parse().unwrap()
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
            description: None,
        }
    }

    fn offer() -> NewOffer {
        NewOffer {
            candidate_first_name: "Ada".into(),
            candidate_last_name: "Lovelace".into(),
            candidate_email: "ada@example.com".into(),
            worker_type: WorkerType::Employee,
            flsa_status: Some(FlsaStatus::NonExempt),
            contractor_entity: None,
            business_name: None,
            legal_employer_id: Uuid::nil(),
            home_location_id: None,
            department_id: None,
            manager_id: None,
            template_id: Uuid::nil(),
            role_ids: vec![Uuid::from_u128(1)],
            pay_lines: vec![hourly(2500)],
            start_date: day("2027-02-01"),
            expires_on: day("2027-01-20"),
            custom_clauses: None,
        }
    }

    fn fields(r: Result<()>) -> Vec<String> {
        match r {
            Err(Error::Validation(errs)) => errs.into_iter().map(|e| e.field).collect(),
            Err(e) => panic!("expected validation error, got {e:?}"),
            Ok(()) => vec![],
        }
    }

    #[test]
    fn status_round_trips_through_its_database_name() {
        for s in [
            OfferStatus::Draft,
            OfferStatus::Sent,
            OfferStatus::Accepted,
            OfferStatus::Declined,
            OfferStatus::Expired,
            OfferStatus::Void,
        ] {
            assert_eq!(OfferStatus::parse(s.as_str()), Some(s));
        }
        assert_eq!(OfferStatus::parse("signed"), None);
    }

    #[test]
    fn valid_employee_offer_passes() {
        assert!(validate_new_offer(&offer(), day("2027-01-01")).is_ok());
    }

    #[test]
    fn table_of_offer_rules() {
        let today = day("2027-01-01");
        type Case = (&'static str, fn(&mut NewOffer), &'static str);
        let cases: &[Case] = &[
            (
                "blank first name",
                |o| o.candidate_first_name = " ".into(),
                "candidate_first_name",
            ),
            (
                "bad email",
                |o| o.candidate_email = "nope".into(),
                "candidate_email",
            ),
            (
                "employee without flsa",
                |o| o.flsa_status = None,
                "flsa_status",
            ),
            (
                "employee with contractor entity",
                |o| o.contractor_entity = Some(ContractorEntity::Individual),
                "contractor_entity",
            ),
            ("no roles", |o| o.role_ids.clear(), "role_ids"),
            (
                "too many roles",
                |o| o.role_ids = (0..11).map(Uuid::from_u128).collect(),
                "role_ids",
            ),
            (
                "expiry in the past",
                |o| o.expires_on = day("2026-12-31"),
                "expires_on",
            ),
            (
                "expiry too far out",
                |o| o.expires_on = day("2027-06-01"),
                "expires_on",
            ),
            (
                "clauses too long",
                |o| o.custom_clauses = Some("x".repeat(10_001)),
                "custom_clauses",
            ),
            (
                "hourly pay below zero",
                |o| o.pay_lines = vec![hourly(0)],
                "pay_lines[0].amount",
            ),
        ];
        for (name, change, field) in cases {
            let mut o = offer();
            change(&mut o);
            let got = fields(validate_new_offer(&o, today));
            assert!(got.contains(&field.to_string()), "{name}: got {got:?}");
        }
    }

    #[test]
    fn contractor_rules_are_mirrored() {
        let today = day("2027-01-01");
        let mut c = offer();
        c.worker_type = WorkerType::Contractor;
        c.flsa_status = None;
        assert_eq!(fields(validate_new_offer(&c, today)), ["contractor_entity"]);
        c.contractor_entity = Some(ContractorEntity::Business);
        assert!(validate_new_offer(&c, today).is_ok());
        c.flsa_status = Some(FlsaStatus::Exempt);
        assert_eq!(fields(validate_new_offer(&c, today)), ["flsa_status"]);
    }

    #[test]
    fn pay_terms_escape_and_name_roles() {
        let role = Uuid::from_u128(7);
        let mut names = BTreeMap::new();
        names.insert(role, "<Photographer>".to_string());
        let mut line = hourly(2550);
        line.role_id = Some(role);
        line.overtime_eligible = true;
        let html = pay_terms_html(&[line, hourly(1000)], &names);
        assert!(html.contains("&lt;Photographer&gt;"));
        assert!(html.contains("$25.50 per hour"));
        assert!(html.contains("overtime eligible"));
        assert!(html.contains("All other roles"));
        assert!(!html.contains("<Photographer>"));
    }
}
