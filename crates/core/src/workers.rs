//! Workers: the person record for W-2 employees and 1099 contractors (PRD §6.2 PPL-1–6, PPL-11, PPL-12).
//!
//! Identity and contact fields are editable with `UpdateWorkerProfile`. Employment fields change only
//! through `EmploymentChange` (used by create and by personnel actions). Sensitive data (TIN, DOB, bank)
//! lives in `SensitiveData`, which the store encrypts; it is never part of `Worker`.
use crate::serde_util::{double_option, trimmed_double_opt, trimmed_opt};
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::Result;
use crate::organization::{Address, is_valid_ein};
use crate::validate::{Validator, is_us_state, looks_like_email};

/// W-2 employee or 1099 contractor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkerType {
    Employee,
    Contractor,
}

impl WorkerType {
    pub fn as_str(self) -> &'static str {
        match self {
            WorkerType::Employee => "employee",
            WorkerType::Contractor => "contractor",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "employee" => WorkerType::Employee,
            "contractor" => WorkerType::Contractor,
            _ => return None,
        })
    }
}

/// Lifecycle status. New records start as `Candidate`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkerStatus {
    #[default]
    Candidate,
    Onboarding,
    Active,
    Inactive,
    Terminated,
}

impl WorkerStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            WorkerStatus::Candidate => "candidate",
            WorkerStatus::Onboarding => "onboarding",
            WorkerStatus::Active => "active",
            WorkerStatus::Inactive => "inactive",
            WorkerStatus::Terminated => "terminated",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "candidate" => WorkerStatus::Candidate,
            "onboarding" => WorkerStatus::Onboarding,
            "active" => WorkerStatus::Active,
            "inactive" => WorkerStatus::Inactive,
            "terminated" => WorkerStatus::Terminated,
            _ => return None,
        })
    }
}

/// FLSA classification. Required for employees, never set for contractors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FlsaStatus {
    NonExempt,
    Exempt,
}

impl FlsaStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            FlsaStatus::NonExempt => "non_exempt",
            FlsaStatus::Exempt => "exempt",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "non_exempt" => FlsaStatus::NonExempt,
            "exempt" => FlsaStatus::Exempt,
            _ => return None,
        })
    }
}

/// Whether a contractor is an individual or a business. Required for contractors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContractorEntity {
    Individual,
    Business,
}

impl ContractorEntity {
    pub fn as_str(self) -> &'static str {
        match self {
            ContractorEntity::Individual => "individual",
            ContractorEntity::Business => "business",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "individual" => ContractorEntity::Individual,
            "business" => ContractorEntity::Business,
            _ => return None,
        })
    }
}

/// Kind of taxpayer identification number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TinType {
    Ssn,
    Ein,
}

impl TinType {
    pub fn as_str(self) -> &'static str {
        match self {
            TinType::Ssn => "ssn",
            TinType::Ein => "ein",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "ssn" => TinType::Ssn,
            "ein" => TinType::Ein,
            _ => return None,
        })
    }
}

/// A person who works for the organization.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Worker {
    pub id: Uuid,
    pub organization_id: Uuid,
    // identity and contact (editable with PATCH)
    pub legal_first_name: String,
    pub legal_middle_name: Option<String>,
    pub legal_last_name: String,
    pub preferred_name: Option<String>,
    /// Unique per organization, case-insensitively.
    pub email: Option<String>,
    pub phone: Option<String>,
    pub address: Option<Address>,
    /// Extra fields defined by the organization (PRD PLT-4). Validation is added by WP-105.
    pub custom_fields: serde_json::Map<String, serde_json::Value>,
    // employment (set on create; changed later only through `apply_employment_change`)
    pub worker_type: WorkerType,
    pub status: WorkerStatus,
    pub legal_employer_id: Uuid,
    pub home_location_id: Option<Uuid>,
    /// Stored only; not validated against departments in this package.
    pub department_id: Option<Uuid>,
    pub manager_id: Option<Uuid>,
    pub flsa_status: Option<FlsaStatus>,
    pub contractor_entity: Option<ContractorEntity>,
    /// Contractors only.
    pub business_name: Option<String>,
    pub start_date: Option<NaiveDate>,
    pub end_date: Option<NaiveDate>,
    /// Last four digits of the TIN, derived from sensitive data. Read-only.
    pub tin_last4: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl Worker {
    /// The preferred name if set, otherwise "First Last".
    pub fn display_name(&self) -> String {
        match &self.preferred_name {
            Some(p) => p.clone(),
            None => format!("{} {}", self.legal_first_name, self.legal_last_name),
        }
    }
}

/// Input for `create_worker`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewWorker {
    pub legal_first_name: String,
    #[serde(default, deserialize_with = "trimmed_opt")]
    pub legal_middle_name: Option<String>,
    pub legal_last_name: String,
    #[serde(default, deserialize_with = "trimmed_opt")]
    pub preferred_name: Option<String>,
    #[serde(default, deserialize_with = "trimmed_opt")]
    pub email: Option<String>,
    #[serde(default, deserialize_with = "trimmed_opt")]
    pub phone: Option<String>,
    pub address: Option<Address>,
    #[serde(default)]
    pub custom_fields: serde_json::Map<String, serde_json::Value>,
    pub worker_type: WorkerType,
    #[serde(default)]
    pub status: WorkerStatus,
    pub legal_employer_id: Uuid,
    pub home_location_id: Option<Uuid>,
    pub department_id: Option<Uuid>,
    pub manager_id: Option<Uuid>,
    pub flsa_status: Option<FlsaStatus>,
    pub contractor_entity: Option<ContractorEntity>,
    #[serde(default, deserialize_with = "trimmed_opt")]
    pub business_name: Option<String>,
    pub start_date: Option<NaiveDate>,
    pub end_date: Option<NaiveDate>,
}

/// Input for `update_worker_profile`. Identity and contact fields only.
///
/// Unknown fields are rejected, so a PATCH that tries to change employment fields
/// (for example `"status"`) fails with a validation error instead of being ignored.
/// Nullable fields use `Option<Option<T>>`: absent means "leave as is", `null` clears.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateWorkerProfile {
    pub legal_first_name: Option<String>,
    #[serde(default, deserialize_with = "trimmed_double_opt")]
    pub legal_middle_name: Option<Option<String>>,
    pub legal_last_name: Option<String>,
    #[serde(default, deserialize_with = "trimmed_double_opt")]
    pub preferred_name: Option<Option<String>>,
    #[serde(default, deserialize_with = "trimmed_double_opt")]
    pub email: Option<Option<String>>,
    #[serde(default, deserialize_with = "trimmed_double_opt")]
    pub phone: Option<Option<String>>,
    #[serde(default, deserialize_with = "double_option")]
    pub address: Option<Option<Address>>,
    pub custom_fields: Option<serde_json::Map<String, serde_json::Value>>,
}

/// Employment fields. Used by `create_worker` (via `NewWorker`) and by personnel actions (WP-104).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EmploymentChange {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker_type: Option<WorkerType>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<WorkerStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legal_employer_id: Option<Uuid>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "double_option"
    )]
    pub home_location_id: Option<Option<Uuid>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "double_option"
    )]
    pub department_id: Option<Option<Uuid>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "double_option"
    )]
    pub manager_id: Option<Option<Uuid>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "double_option"
    )]
    pub flsa_status: Option<Option<FlsaStatus>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "double_option"
    )]
    pub contractor_entity: Option<Option<ContractorEntity>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "trimmed_double_opt"
    )]
    pub business_name: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "double_option"
    )]
    pub start_date: Option<Option<NaiveDate>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "double_option"
    )]
    pub end_date: Option<Option<NaiveDate>>,
}

/// Sensitive data. Stored encrypted; reads and writes are audited.
///
/// `Debug` is redacted so that the TIN and bank data cannot reach logs by accident.
#[derive(Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SensitiveData {
    /// SSN "123-45-6789" or EIN "12-3456789". Requires `tin_type`.
    #[serde(default, deserialize_with = "trimmed_opt")]
    pub tin: Option<String>,
    pub tin_type: Option<TinType>,
    pub date_of_birth: Option<NaiveDate>,
    /// 9-digit ABA routing number with a valid check digit.
    #[serde(default, deserialize_with = "trimmed_opt")]
    pub bank_routing: Option<String>,
    /// 4–17 digits.
    #[serde(default, deserialize_with = "trimmed_opt")]
    pub bank_account: Option<String>,
}

impl std::fmt::Debug for SensitiveData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SensitiveData(<redacted>)")
    }
}

/// A PATCH of sensitive data (WP-113). Absent fields keep their stored value, `null` clears the
/// field, and a value replaces it. Unknown keys (for example `ssn`) are rejected.
///
/// `Debug` is redacted, like `SensitiveData`.
#[derive(Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SensitivePatch {
    #[serde(default, deserialize_with = "trimmed_double_opt")]
    pub tin: Option<Option<String>>,
    #[serde(default, deserialize_with = "double_option")]
    pub tin_type: Option<Option<TinType>>,
    #[serde(default, deserialize_with = "double_option")]
    pub date_of_birth: Option<Option<NaiveDate>>,
    #[serde(default, deserialize_with = "trimmed_double_opt")]
    pub bank_routing: Option<Option<String>>,
    #[serde(default, deserialize_with = "trimmed_double_opt")]
    pub bank_account: Option<Option<String>>,
}

impl SensitivePatch {
    /// The data after this patch: each present field replaces the current value, null clears it.
    pub fn apply(&self, current: SensitiveData) -> SensitiveData {
        let mut out = current;
        if let Some(v) = &self.tin {
            out.tin = v.clone();
        }
        if let Some(v) = self.tin_type {
            out.tin_type = v;
        }
        if let Some(v) = self.date_of_birth {
            out.date_of_birth = v;
        }
        if let Some(v) = &self.bank_routing {
            out.bank_routing = v.clone();
        }
        if let Some(v) = &self.bank_account {
            out.bank_account = v.clone();
        }
        out
    }
}

impl std::fmt::Debug for SensitivePatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SensitivePatch(<redacted>)")
    }
}

/// Filters for `list_workers`. `q` matches legal first/last name, preferred name or email, case-insensitively.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkerFilter {
    pub status: Option<WorkerStatus>,
    pub worker_type: Option<WorkerType>,
    pub location_id: Option<Uuid>,
    #[serde(default, deserialize_with = "trimmed_opt")]
    pub q: Option<String>,
}

// ---------- validation ----------

/// Checks a present optional text field: it must not be blank and must fit `max`.
fn check_opt_text(v: &mut Validator, field: &str, value: Option<&str>, max: usize) {
    if let Some(s) = value {
        v.required(field, s, max);
    }
}

fn check_email(v: &mut Validator, value: Option<&str>) {
    if let Some(e) = value {
        v.check(
            looks_like_email(e.trim()),
            "email",
            "must be a valid email address",
        );
    }
}

fn check_phone(v: &mut Validator, value: Option<&str>) {
    check_opt_text(v, "phone", value, 30);
}

/// Same rules as the organization address (`organization::validate_*`).
fn check_address(v: &mut Validator, prefix: &str, a: &Address) {
    v.required(&format!("{prefix}.line1"), &a.line1, 200);
    v.optional(&format!("{prefix}.line2"), a.line2.as_deref(), 200);
    v.required(&format!("{prefix}.city"), &a.city, 100);
    v.check(
        is_us_state(&a.state),
        &format!("{prefix}.state"),
        "must be a two-letter US state code",
    );
    let z = a.postal_code.as_bytes();
    let zip_ok = (z.len() == 5 && z.iter().all(u8::is_ascii_digit))
        || (z.len() == 10
            && z[5] == b'-'
            && z.iter()
                .enumerate()
                .all(|(i, c)| i == 5 || c.is_ascii_digit()));
    v.check(
        zip_ok,
        &format!("{prefix}.postal_code"),
        "must be a ZIP code like 32801 or 32801-1234",
    );
}

/// The employment fields that the whole-record rules look at.
struct EmploymentRules<'a> {
    worker_type: WorkerType,
    flsa_status: Option<FlsaStatus>,
    contractor_entity: Option<ContractorEntity>,
    business_name: Option<&'a str>,
    start_date: Option<NaiveDate>,
    end_date: Option<NaiveDate>,
}

fn check_employment(v: &mut Validator, r: &EmploymentRules) {
    match r.worker_type {
        WorkerType::Employee => {
            v.check(
                r.flsa_status.is_some(),
                "flsa_status",
                "is required for employees",
            );
            v.check(
                r.contractor_entity.is_none(),
                "contractor_entity",
                "must be empty for employees",
            );
            v.check(
                r.business_name.is_none(),
                "business_name",
                "must be empty for employees",
            );
        }
        WorkerType::Contractor => {
            v.check(
                r.flsa_status.is_none(),
                "flsa_status",
                "must be empty for contractors",
            );
            v.check(
                r.contractor_entity.is_some(),
                "contractor_entity",
                "is required for contractors",
            );
            check_opt_text(v, "business_name", r.business_name, 200);
        }
    }
    if let Some(start) = r.start_date {
        v.date("start_date", start);
    }
    if let Some(end) = r.end_date {
        v.date("end_date", end);
    }
    if let (Some(start), Some(end)) = (r.start_date, r.end_date) {
        v.check(end >= start, "end_date", "must be on or after start_date");
    }
}

/// Validates a new worker: identity, contact, address and employment rules.
///
/// Workers always start as candidates (WP-112): activation is a hire action, and an end date is set by a
/// termination action, so `status` must be `Candidate` and `end_date` must be absent.
pub fn validate_new_worker(input: &NewWorker) -> Result<()> {
    let mut v = Validator::new();
    v.check(
        input.status == WorkerStatus::Candidate,
        "status",
        "new workers start as candidates; use a hire action to activate",
    );
    v.check(
        input.end_date.is_none(),
        "end_date",
        "set by a termination action",
    );
    v.required("legal_first_name", &input.legal_first_name, 100);
    check_opt_text(
        &mut v,
        "legal_middle_name",
        input.legal_middle_name.as_deref(),
        100,
    );
    v.required("legal_last_name", &input.legal_last_name, 100);
    check_opt_text(
        &mut v,
        "preferred_name",
        input.preferred_name.as_deref(),
        100,
    );
    check_email(&mut v, input.email.as_deref());
    check_phone(&mut v, input.phone.as_deref());
    if let Some(a) = &input.address {
        check_address(&mut v, "address", a);
    }
    check_employment(
        &mut v,
        &EmploymentRules {
            worker_type: input.worker_type,
            flsa_status: input.flsa_status,
            contractor_entity: input.contractor_entity,
            business_name: input.business_name.as_deref(),
            start_date: input.start_date,
            end_date: input.end_date,
        },
    );
    v.finish()
}

/// Validates a profile patch. Only the fields that are present are checked.
pub fn validate_update_worker_profile(input: &UpdateWorkerProfile) -> Result<()> {
    let mut v = Validator::new();
    if let Some(name) = &input.legal_first_name {
        v.required("legal_first_name", name, 100);
    }
    if let Some(name) = &input.legal_last_name {
        v.required("legal_last_name", name, 100);
    }
    if let Some(name) = &input.legal_middle_name {
        check_opt_text(&mut v, "legal_middle_name", name.as_deref(), 100);
    }
    if let Some(name) = &input.preferred_name {
        check_opt_text(&mut v, "preferred_name", name.as_deref(), 100);
    }
    if let Some(email) = &input.email {
        check_email(&mut v, email.as_deref());
    }
    if let Some(phone) = &input.phone {
        check_phone(&mut v, phone.as_deref());
    }
    if let Some(Some(a)) = &input.address {
        check_address(&mut v, "address", a);
    }
    v.finish()
}

/// Whole-record employment rules for an existing worker, applied after any employment change.
pub fn validate_employment(w: &Worker) -> Result<()> {
    let mut v = Validator::new();
    check_employment(
        &mut v,
        &EmploymentRules {
            worker_type: w.worker_type,
            flsa_status: w.flsa_status,
            contractor_entity: w.contractor_entity,
            business_name: w.business_name.as_deref(),
            start_date: w.start_date,
            end_date: w.end_date,
        },
    );
    v.check(
        w.manager_id != Some(w.id),
        "manager_id",
        "cannot be the worker themself",
    );
    v.finish()
}

/// Validates sensitive data. `today` bounds the date of birth ("not in the future").
pub fn validate_sensitive(input: &SensitiveData, today: NaiveDate) -> Result<()> {
    let mut v = Validator::new();
    if input.tin_type.is_some() && input.tin.is_none() {
        v.error("tin_type", "set together with tin");
    }
    if let Some(tin) = &input.tin {
        match input.tin_type {
            None => v.error("tin_type", "is required when tin is given"),
            Some(TinType::Ssn) => v.check(
                is_valid_ssn(tin),
                "tin",
                "must look like 123-45-6789 for an SSN",
            ),
            Some(TinType::Ein) => v.check(
                is_valid_ein(tin),
                "tin",
                "must look like 12-3456789 for an EIN",
            ),
        }
    }
    if let Some(dob) = input.date_of_birth {
        v.check(dob <= today, "date_of_birth", "must not be in the future");
        v.date("date_of_birth", dob);
    }
    if let Some(routing) = &input.bank_routing {
        v.check(
            aba_checksum_ok(routing),
            "bank_routing",
            "must be a 9-digit routing number with a valid check digit",
        );
    }
    if let Some(account) = &input.bank_account {
        let ok = (4..=17).contains(&account.len()) && account.bytes().all(|b| b.is_ascii_digit());
        v.check(ok, "bank_account", "must be 4 to 17 digits");
    }
    match (&input.bank_routing, &input.bank_account) {
        (Some(_), None) => v.error("bank_account", "set together with bank_routing"),
        (None, Some(_)) => v.error("bank_routing", "set together with bank_account"),
        _ => {}
    }
    v.finish()
}

/// "123-45-6789"
pub fn is_valid_ssn(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 11
        && b[3] == b'-'
        && b[6] == b'-'
        && b.iter()
            .enumerate()
            .all(|(i, c)| i == 3 || i == 6 || c.is_ascii_digit())
}

/// ABA routing number check: 3*(d1+d4+d7) + 7*(d2+d5+d8) + (d3+d6+d9) must be divisible by 10.
pub fn aba_checksum_ok(s: &str) -> bool {
    if s.len() != 9 || !s.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    let d = |i: usize| u32::from(s.as_bytes()[i] - b'0');
    let sum = 3 * (d(0) + d(3) + d(6)) + 7 * (d(1) + d(4) + d(7)) + (d(2) + d(5) + d(8));
    sum % 10 == 0
}

#[cfg(test)]
mod input_rules_tests {
    use super::*;
    use crate::Error;
    use serde_json::{Value, json};

    const EMPLOYER_ID: &str = "00000000-0000-0000-0000-000000000001";

    fn new_worker_json() -> Value {
        json!({
            "legal_first_name": "Ada",
            "legal_last_name": "Lovelace",
            "worker_type": "employee",
            "legal_employer_id": EMPLOYER_ID,
            "flsa_status": "non_exempt",
            "start_date": "2026-01-05"
        })
    }

    /// The field names of a validation error, in order (empty when valid).
    fn field_names(r: Result<()>) -> Vec<String> {
        match r {
            Ok(()) => Vec::new(),
            Err(Error::Validation(errs)) => errs.into_iter().map(|e| e.field).collect(),
            Err(e) => panic!("unexpected error {e:?}"),
        }
    }

    #[test]
    fn unknown_fields_are_rejected_on_every_input() {
        let mut v = new_worker_json();
        assert!(serde_json::from_value::<NewWorker>(v.clone()).is_ok());
        v["salary"] = json!(1);
        assert!(serde_json::from_value::<NewWorker>(v).is_err());

        assert!(serde_json::from_value::<UpdateWorkerProfile>(json!({"email": null})).is_ok());
        assert!(
            serde_json::from_value::<UpdateWorkerProfile>(json!({"status": "active"})).is_err()
        );
        assert!(serde_json::from_value::<EmploymentChange>(json!({"status": "active"})).is_ok());
        assert!(serde_json::from_value::<EmploymentChange>(json!({"salary": 1})).is_err());
        assert!(
            serde_json::from_value::<SensitiveData>(
                json!({"tin": "123-45-6789", "tin_type": "ssn"})
            )
            .is_ok()
        );
        assert!(serde_json::from_value::<SensitiveData>(json!({"ssn": "123-45-6789"})).is_err());
        assert!(serde_json::from_value::<WorkerFilter>(json!({"q": "ada"})).is_ok());
        assert!(serde_json::from_value::<WorkerFilter>(json!({"name": "ada"})).is_err());
    }

    #[test]
    fn optional_text_is_trimmed_and_blank_becomes_none() {
        let mut v = new_worker_json();
        v["email"] = json!("  ada@example.com ");
        v["phone"] = json!("   ");
        v["preferred_name"] = json!(" Countess ");
        let w: NewWorker = serde_json::from_value(v).unwrap();
        assert_eq!(w.email.as_deref(), Some("ada@example.com"));
        assert_eq!(w.phone, None);
        assert_eq!(w.preferred_name.as_deref(), Some("Countess"));

        let p: UpdateWorkerProfile =
            serde_json::from_value(json!({"phone": " ", "email": " a@b.co "})).unwrap();
        assert_eq!(p.phone, Some(None));
        assert_eq!(p.email, Some(Some("a@b.co".into())));
    }

    #[test]
    fn names_reject_control_characters_and_dates_are_bounded() {
        let mut v = new_worker_json();
        v["legal_first_name"] = json!("Ad\u{0}a");
        let w: NewWorker = serde_json::from_value(v).unwrap();
        assert_eq!(field_names(validate_new_worker(&w)), ["legal_first_name"]);

        let mut v = new_worker_json();
        v["start_date"] = json!("1899-12-31");
        let w: NewWorker = serde_json::from_value(v).unwrap();
        assert_eq!(field_names(validate_new_worker(&w)), ["start_date"]);
    }

    #[test]
    fn sensitive_text_is_trimmed() {
        let p: SensitivePatch =
            serde_json::from_value(json!({"bank_account": " 123456789 ", "tin": "  "})).unwrap();
        assert_eq!(p.bank_account, Some(Some("123456789".into())));
        assert_eq!(p.tin, Some(None));
        let d: SensitiveData =
            serde_json::from_value(json!({"bank_routing": " 011000015 "})).unwrap();
        assert_eq!(d.bank_routing.as_deref(), Some("011000015"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Error;

    fn addr() -> Address {
        Address {
            line1: "1 Main St".into(),
            line2: None,
            city: "Orlando".into(),
            state: "FL".into(),
            postal_code: "32801".into(),
        }
    }

    fn employee() -> NewWorker {
        NewWorker {
            legal_first_name: "Ada".into(),
            legal_middle_name: None,
            legal_last_name: "Lovelace".into(),
            preferred_name: None,
            email: Some("ada@example.com".into()),
            phone: None,
            address: Some(addr()),
            custom_fields: Default::default(),
            worker_type: WorkerType::Employee,
            status: WorkerStatus::Candidate,
            legal_employer_id: Uuid::nil(),
            home_location_id: None,
            department_id: None,
            manager_id: None,
            flsa_status: Some(FlsaStatus::NonExempt),
            contractor_entity: None,
            business_name: None,
            start_date: NaiveDate::from_ymd_opt(2026, 1, 5),
            end_date: None,
        }
    }

    fn contractor() -> NewWorker {
        NewWorker {
            worker_type: WorkerType::Contractor,
            flsa_status: None,
            contractor_entity: Some(ContractorEntity::Business),
            business_name: Some("Lovelace Analytics LLC".into()),
            ..employee()
        }
    }

    /// The field names of a validation error, in order.
    fn fields(r: Result<()>) -> Vec<String> {
        let Err(Error::Validation(errs)) = r else {
            panic!("expected validation error, got {r:?}")
        };
        errs.into_iter().map(|e| e.field).collect()
    }

    fn worker() -> Worker {
        let t = Utc::now();
        Worker {
            id: Uuid::now_v7(),
            organization_id: Uuid::nil(),
            legal_first_name: "Ada".into(),
            legal_middle_name: None,
            legal_last_name: "Lovelace".into(),
            preferred_name: None,
            email: None,
            phone: None,
            address: None,
            custom_fields: Default::default(),
            worker_type: WorkerType::Employee,
            status: WorkerStatus::Active,
            legal_employer_id: Uuid::nil(),
            home_location_id: None,
            department_id: None,
            manager_id: None,
            flsa_status: Some(FlsaStatus::Exempt),
            contractor_entity: None,
            business_name: None,
            start_date: None,
            end_date: None,
            tin_last4: None,
            created_at: t,
            updated_at: t,
        }
    }

    #[test]
    fn enums_round_trip() {
        for s in [WorkerStatus::Candidate, WorkerStatus::Terminated] {
            assert_eq!(WorkerStatus::parse(s.as_str()), Some(s));
        }
        assert_eq!(
            WorkerType::parse("contractor"),
            Some(WorkerType::Contractor)
        );
        assert_eq!(FlsaStatus::parse("non_exempt"), Some(FlsaStatus::NonExempt));
        assert_eq!(
            ContractorEntity::parse(ContractorEntity::Individual.as_str()),
            Some(ContractorEntity::Individual)
        );
        assert_eq!(TinType::parse("ein"), Some(TinType::Ein));
        assert_eq!(WorkerStatus::parse("retired"), None);
        assert_eq!(WorkerStatus::default(), WorkerStatus::Candidate);
    }

    #[test]
    fn valid_employee_and_contractor_pass() {
        assert!(validate_new_worker(&employee()).is_ok());
        assert!(validate_new_worker(&contractor()).is_ok());
    }

    #[test]
    fn employee_without_flsa_rejected() {
        let w = NewWorker {
            flsa_status: None,
            ..employee()
        };
        assert_eq!(fields(validate_new_worker(&w)), ["flsa_status"]);
    }

    #[test]
    fn contractor_with_flsa_rejected() {
        let w = NewWorker {
            flsa_status: Some(FlsaStatus::Exempt),
            ..contractor()
        };
        assert_eq!(fields(validate_new_worker(&w)), ["flsa_status"]);
    }

    #[test]
    fn contractor_requires_entity_and_employee_forbids_it() {
        let c = NewWorker {
            contractor_entity: None,
            ..contractor()
        };
        assert_eq!(fields(validate_new_worker(&c)), ["contractor_entity"]);

        let e = NewWorker {
            contractor_entity: Some(ContractorEntity::Individual),
            business_name: Some("Nope".into()),
            ..employee()
        };
        assert_eq!(
            fields(validate_new_worker(&e)),
            ["contractor_entity", "business_name"]
        );
    }

    #[test]
    fn new_workers_start_as_candidates_without_an_end_date() {
        for status in [
            WorkerStatus::Onboarding,
            WorkerStatus::Active,
            WorkerStatus::Inactive,
            WorkerStatus::Terminated,
        ] {
            let w = NewWorker {
                status,
                ..employee()
            };
            assert_eq!(fields(validate_new_worker(&w)), ["status"], "{status:?}");
        }
        let ended = NewWorker {
            end_date: NaiveDate::from_ymd_opt(2026, 3, 1),
            ..employee()
        };
        assert_eq!(fields(validate_new_worker(&ended)), ["end_date"]);
        let both = NewWorker {
            status: WorkerStatus::Terminated,
            end_date: NaiveDate::from_ymd_opt(2026, 3, 1),
            ..employee()
        };
        assert_eq!(fields(validate_new_worker(&both)), ["status", "end_date"]);
    }

    #[test]
    fn end_before_start_rejected() {
        // Checked on the whole record (validate_employment): a new worker has no end date.
        let mut w = worker();
        w.start_date = NaiveDate::from_ymd_opt(2026, 3, 1);
        w.end_date = NaiveDate::from_ymd_opt(2026, 2, 28);
        assert_eq!(fields(validate_employment(&w)), ["end_date"]);
        w.end_date = NaiveDate::from_ymd_opt(2026, 3, 1);
        assert!(validate_employment(&w).is_ok());
    }

    #[test]
    fn identity_and_contact_checked() {
        let w = NewWorker {
            legal_first_name: " ".into(),
            legal_last_name: "x".repeat(101),
            email: Some("not-an-email".into()),
            phone: Some("1".repeat(31)),
            preferred_name: Some("".into()),
            address: Some(Address {
                state: "XX".into(),
                ..addr()
            }),
            ..employee()
        };
        assert_eq!(
            fields(validate_new_worker(&w)),
            [
                "legal_first_name",
                "legal_last_name",
                "preferred_name",
                "email",
                "phone",
                "address.state"
            ]
        );
    }

    #[test]
    fn profile_patch_checks_only_present_fields() {
        assert!(validate_update_worker_profile(&UpdateWorkerProfile::default()).is_ok());
        let clear = UpdateWorkerProfile {
            email: Some(None),
            phone: Some(None),
            ..Default::default()
        };
        assert!(validate_update_worker_profile(&clear).is_ok());
        let bad = UpdateWorkerProfile {
            legal_last_name: Some("  ".into()),
            email: Some(Some("a@b".into())),
            ..Default::default()
        };
        assert_eq!(
            fields(validate_update_worker_profile(&bad)),
            ["legal_last_name", "email"]
        );
    }

    #[test]
    fn whole_record_employment_rules() {
        assert!(validate_employment(&worker()).is_ok());

        let mut contractor_with_flsa = worker();
        contractor_with_flsa.worker_type = WorkerType::Contractor;
        contractor_with_flsa.contractor_entity = Some(ContractorEntity::Individual);
        assert_eq!(
            fields(validate_employment(&contractor_with_flsa)),
            ["flsa_status"]
        );

        let mut self_manager = worker();
        self_manager.manager_id = Some(self_manager.id);
        assert_eq!(fields(validate_employment(&self_manager)), ["manager_id"]);
    }

    #[test]
    fn display_name_prefers_preferred_name() {
        let mut w = worker();
        assert_eq!(w.display_name(), "Ada Lovelace");
        w.preferred_name = Some("Countess".into());
        assert_eq!(w.display_name(), "Countess");
    }

    #[test]
    fn aba_checksum_table() {
        assert!(aba_checksum_ok("011000015"));
        assert!(!aba_checksum_ok("011000016"));
        assert!(!aba_checksum_ok("01100001"));
        assert!(!aba_checksum_ok("01100001a"));
    }

    #[test]
    fn ssn_format_table() {
        assert!(is_valid_ssn("123-45-6789"));
        assert!(!is_valid_ssn("123456789"));
        assert!(!is_valid_ssn("12-345-6789"));
        assert!(!is_valid_ssn("123-45-678a"));
    }

    fn today() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 6, 1).unwrap()
    }

    #[test]
    fn tin_format_must_match_type() {
        let ssn_ok = SensitiveData {
            tin: Some("123-45-6789".into()),
            tin_type: Some(TinType::Ssn),
            ..Default::default()
        };
        assert!(validate_sensitive(&ssn_ok, today()).is_ok());

        let ein_ok = SensitiveData {
            tin: Some("12-3456789".into()),
            tin_type: Some(TinType::Ein),
            ..Default::default()
        };
        assert!(validate_sensitive(&ein_ok, today()).is_ok());

        let ein_as_ssn = SensitiveData {
            tin: Some("12-3456789".into()),
            tin_type: Some(TinType::Ssn),
            ..Default::default()
        };
        assert_eq!(fields(validate_sensitive(&ein_as_ssn, today())), ["tin"]);

        let ssn_as_ein = SensitiveData {
            tin: Some("123-45-6789".into()),
            tin_type: Some(TinType::Ein),
            ..Default::default()
        };
        assert_eq!(fields(validate_sensitive(&ssn_as_ein, today())), ["tin"]);

        let no_type = SensitiveData {
            tin: Some("123-45-6789".into()),
            ..Default::default()
        };
        assert_eq!(fields(validate_sensitive(&no_type, today())), ["tin_type"]);
    }

    #[test]
    fn dob_bounds() {
        let future = SensitiveData {
            date_of_birth: NaiveDate::from_ymd_opt(2026, 6, 2),
            ..Default::default()
        };
        assert_eq!(
            fields(validate_sensitive(&future, today())),
            ["date_of_birth"]
        );
        let today_ok = SensitiveData {
            date_of_birth: Some(today()),
            ..Default::default()
        };
        assert!(validate_sensitive(&today_ok, today()).is_ok());
        let too_old = SensitiveData {
            date_of_birth: NaiveDate::from_ymd_opt(1899, 12, 31),
            ..Default::default()
        };
        assert_eq!(
            fields(validate_sensitive(&too_old, today())),
            ["date_of_birth"]
        );
    }

    #[test]
    fn bank_fields_checked() {
        let ok = SensitiveData {
            bank_routing: Some("011000015".into()),
            bank_account: Some("123456789".into()),
            ..Default::default()
        };
        assert!(validate_sensitive(&ok, today()).is_ok());
        let bad = SensitiveData {
            bank_routing: Some("011000016".into()),
            bank_account: Some("123".into()),
            ..Default::default()
        };
        assert_eq!(
            fields(validate_sensitive(&bad, today())),
            ["bank_routing", "bank_account"]
        );
    }

    #[test]
    fn sensitive_debug_is_redacted() {
        let s = SensitiveData {
            tin: Some("123-45-6789".into()),
            ..Default::default()
        };
        assert!(!format!("{s:?}").contains("6789"));
    }

    #[test]
    fn sensitive_patch_keeps_clears_and_replaces() {
        let current = SensitiveData {
            tin: Some("123-45-6789".into()),
            tin_type: Some(TinType::Ssn),
            date_of_birth: NaiveDate::from_ymd_opt(1990, 4, 12),
            bank_routing: Some("011000015".into()),
            bank_account: Some("123456789".into()),
        };
        // Absent keeps everything.
        assert_eq!(SensitivePatch::default().apply(current.clone()), current);
        // A bank pair replaces together and keeps the TIN and DOB.
        let bank: SensitivePatch =
            serde_json::from_str(r#"{"bank_account": "9876543210", "bank_routing": "011000015"}"#)
                .unwrap();
        let out = bank.apply(current.clone());
        assert_eq!(out.bank_account.as_deref(), Some("9876543210"));
        assert_eq!(out.tin, current.tin);
        assert_eq!(out.date_of_birth, current.date_of_birth);
        // Null clears one field.
        let clear: SensitivePatch = serde_json::from_str(r#"{"date_of_birth": null}"#).unwrap();
        let out = clear.apply(current.clone());
        assert_eq!(out.date_of_birth, None);
        assert_eq!(out.tin, current.tin);
    }

    #[test]
    fn sensitive_patch_rejects_unknown_keys() {
        let r: std::result::Result<SensitivePatch, _> = serde_json::from_str(r#"{"ssn": "123"}"#);
        assert!(r.is_err());
    }

    #[test]
    fn sensitive_patch_debug_is_redacted() {
        let p: SensitivePatch = serde_json::from_str(r#"{"tin": "123-45-6789"}"#).unwrap();
        assert!(!format!("{p:?}").contains("6789"));
    }

    #[test]
    fn tin_type_needs_tin_and_bank_fields_pair_up() {
        let type_only = SensitiveData {
            tin_type: Some(TinType::Ssn),
            ..Default::default()
        };
        assert_eq!(
            fields(validate_sensitive(&type_only, today())),
            ["tin_type"]
        );

        let routing_only = SensitiveData {
            bank_routing: Some("011000015".into()),
            ..Default::default()
        };
        assert_eq!(
            fields(validate_sensitive(&routing_only, today())),
            ["bank_account"]
        );
        let account_only = SensitiveData {
            bank_account: Some("123456789".into()),
            ..Default::default()
        };
        assert_eq!(
            fields(validate_sensitive(&account_only, today())),
            ["bank_routing"]
        );
    }

    #[test]
    fn patch_null_clears_and_absent_leaves() {
        let p: UpdateWorkerProfile = serde_json::from_str(r#"{"phone": null}"#).unwrap();
        assert_eq!(p.phone, Some(None));
        assert_eq!(p.email, None);
        let p: UpdateWorkerProfile = serde_json::from_str(r#"{"phone": "555"}"#).unwrap();
        assert_eq!(p.phone, Some(Some("555".into())));
    }

    #[test]
    fn patch_rejects_employment_fields() {
        let r: std::result::Result<UpdateWorkerProfile, _> =
            serde_json::from_str(r#"{"status": "active"}"#);
        assert!(r.is_err());
        let r: std::result::Result<UpdateWorkerProfile, _> =
            serde_json::from_str(r#"{"worker_type": "contractor"}"#);
        assert!(r.is_err());
    }

    #[test]
    fn employment_change_round_trips_absent_null_and_value() {
        let c: EmploymentChange =
            serde_json::from_str(r#"{"manager_id": null, "status": "active"}"#).unwrap();
        assert_eq!(c.manager_id, Some(None));
        assert_eq!(c.department_id, None);
        let back: EmploymentChange =
            serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
        assert_eq!(back, c);
    }
}
