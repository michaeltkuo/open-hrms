//! Job roles: kinds of work ("Second Shooter", "Cashier") used as org setup data
//! by agreements, shifts and time entries (PRD §6.3 ROL-1, ROL-2, ROL-6).
//! Not to be confused with access roles (`crate::auth::AccessRole`).
use chrono::{DateTime, Utc};
use serde::{Deserialize, Deserializer, Serialize};
use uuid::Uuid;

use crate::money::Cents;
use crate::serde_util::{trimmed_double_opt, trimmed_opt};
use crate::validate::Validator;
use crate::{Error, FieldError, Result};

/// How a worker in this role is usually paid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PayBasis {
    Hourly,
    PerEvent,
    PerShift,
    Daily,
    Salary,
    ProjectFee,
    /// Paid per unit produced (same spelling as agreement lines).
    PerUnit,
    /// Paid a share of sales (same spelling as agreement lines).
    Commission,
}

impl PayBasis {
    pub fn as_str(self) -> &'static str {
        match self {
            PayBasis::Hourly => "hourly",
            PayBasis::PerEvent => "per_event",
            PayBasis::PerShift => "per_shift",
            PayBasis::Daily => "daily",
            PayBasis::Salary => "salary",
            PayBasis::ProjectFee => "project_fee",
            PayBasis::PerUnit => "per_unit",
            PayBasis::Commission => "commission",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "hourly" => PayBasis::Hourly,
            "per_event" => PayBasis::PerEvent,
            "per_shift" => PayBasis::PerShift,
            "daily" => PayBasis::Daily,
            "salary" => PayBasis::Salary,
            "project_fee" => PayBasis::ProjectFee,
            "per_unit" => PayBasis::PerUnit,
            "commission" => PayBasis::Commission,
            _ => return None,
        })
    }
}

/// Which kind of worker may fill the role.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkerEligibility {
    Employees,
    Contractors,
    Both,
}

impl WorkerEligibility {
    pub fn as_str(self) -> &'static str {
        match self {
            WorkerEligibility::Employees => "employees",
            WorkerEligibility::Contractors => "contractors",
            WorkerEligibility::Both => "both",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "employees" => WorkerEligibility::Employees,
            "contractors" => WorkerEligibility::Contractors,
            "both" => WorkerEligibility::Both,
            _ => return None,
        })
    }
}

/// EEO-1 job categories used in federal workforce reporting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Eeo1Category {
    ExecutiveSeniorOfficials,
    FirstMidOfficials,
    Professionals,
    Technicians,
    SalesWorkers,
    AdministrativeSupport,
    CraftWorkers,
    Operatives,
    LaborersHelpers,
    ServiceWorkers,
}

impl Eeo1Category {
    pub fn as_str(self) -> &'static str {
        match self {
            Eeo1Category::ExecutiveSeniorOfficials => "executive_senior_officials",
            Eeo1Category::FirstMidOfficials => "first_mid_officials",
            Eeo1Category::Professionals => "professionals",
            Eeo1Category::Technicians => "technicians",
            Eeo1Category::SalesWorkers => "sales_workers",
            Eeo1Category::AdministrativeSupport => "administrative_support",
            Eeo1Category::CraftWorkers => "craft_workers",
            Eeo1Category::Operatives => "operatives",
            Eeo1Category::LaborersHelpers => "laborers_helpers",
            Eeo1Category::ServiceWorkers => "service_workers",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "executive_senior_officials" => Eeo1Category::ExecutiveSeniorOfficials,
            "first_mid_officials" => Eeo1Category::FirstMidOfficials,
            "professionals" => Eeo1Category::Professionals,
            "technicians" => Eeo1Category::Technicians,
            "sales_workers" => Eeo1Category::SalesWorkers,
            "administrative_support" => Eeo1Category::AdministrativeSupport,
            "craft_workers" => Eeo1Category::CraftWorkers,
            "operatives" => Eeo1Category::Operatives,
            "laborers_helpers" => Eeo1Category::LaborersHelpers,
            "service_workers" => Eeo1Category::ServiceWorkers,
            _ => return None,
        })
    }
}

/// A kind of work an organization offers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JobRole {
    pub id: Uuid,
    pub organization_id: Uuid,
    /// Required, at most 100 characters, unique per organization (case-insensitive).
    pub name: String,
    /// At most 2000 characters.
    pub description: Option<String>,
    pub default_pay_basis: PayBasis,
    /// Suggested rate only; never enforced on a worker's agreement. Zero or more when present.
    pub default_rate: Option<Cents>,
    pub eligibility: WorkerEligibility,
    /// Workers' compensation class code, 1 to 10 digits (e.g. "8810").
    pub workers_comp_code: Option<String>,
    pub eeo1_category: Option<Eeo1Category>,
    /// Whether the role may be treated as FLSA-exempt. Only salaried roles may.
    pub flsa_exempt_eligible: bool,
    pub active: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewJobRole {
    pub name: String,
    #[serde(default, deserialize_with = "trimmed_opt")]
    pub description: Option<String>,
    pub default_pay_basis: PayBasis,
    pub default_rate: Option<Cents>,
    pub eligibility: WorkerEligibility,
    #[serde(default, deserialize_with = "trimmed_opt")]
    pub workers_comp_code: Option<String>,
    pub eeo1_category: Option<Eeo1Category>,
    /// Defaults to `false` when absent.
    pub flsa_exempt_eligible: Option<bool>,
}

/// Partial update. Nullable fields are `Option<Option<T>>`: absent = leave unchanged,
/// `null` = clear, a value = set.
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct UpdateJobRole {
    pub name: Option<String>,
    #[serde(default, deserialize_with = "trimmed_double_opt")]
    pub description: Option<Option<String>>,
    pub default_pay_basis: Option<PayBasis>,
    #[serde(default, deserialize_with = "double_option")]
    pub default_rate: Option<Option<Cents>>,
    pub eligibility: Option<WorkerEligibility>,
    #[serde(default, deserialize_with = "trimmed_double_opt")]
    pub workers_comp_code: Option<Option<String>>,
    #[serde(default, deserialize_with = "double_option")]
    pub eeo1_category: Option<Option<Eeo1Category>>,
    pub flsa_exempt_eligible: Option<bool>,
    pub active: Option<bool>,
}

/// Lets `null` be told apart from an absent field for `Option<Option<T>>` inputs.
fn double_option<'de, T, D>(de: D) -> std::result::Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: Deserializer<'de>,
{
    Option::<T>::deserialize(de).map(Some)
}

pub const MAX_NAME: usize = 100;
pub const MAX_DESCRIPTION: usize = 2000;
pub const MAX_COMP_CODE: usize = 10;

/// Workers' comp codes are 1 to 10 ASCII digits.
fn is_valid_comp_code(s: &str) -> bool {
    !s.is_empty() && s.len() <= MAX_COMP_CODE && s.bytes().all(|b| b.is_ascii_digit())
}

fn exempt_requires_salary(v: &mut Validator, exempt: bool, basis: PayBasis) {
    v.check(
        !exempt || basis == PayBasis::Salary,
        "flsa_exempt_eligible",
        "exempt roles must be salaried",
    );
}

/// Checks a new job role. Reports every bad field at once.
pub fn validate_new_job_role(input: &NewJobRole) -> Result<()> {
    let mut v = Validator::new();
    v.required("name", &input.name, MAX_NAME);
    v.optional("description", input.description.as_deref(), MAX_DESCRIPTION);
    if let Some(rate) = input.default_rate {
        v.money("default_rate", rate);
    }
    if let Some(code) = &input.workers_comp_code {
        v.check(
            is_valid_comp_code(code),
            "workers_comp_code",
            "must be 1 to 10 digits",
        );
    }
    exempt_requires_salary(
        &mut v,
        input.flsa_exempt_eligible.unwrap_or(false),
        input.default_pay_basis,
    );
    v.finish()
}

/// Checks a partial update. Only the fields present in `input` are checked here.
/// The exempt/salary rule is also re-checked by the store against the merged record,
/// because the stored pay basis may not be in `input`.
pub fn validate_update_job_role(input: &UpdateJobRole) -> Result<()> {
    let mut v = Validator::new();
    if let Some(name) = &input.name {
        v.required("name", name, MAX_NAME);
    }
    if let Some(Some(desc)) = &input.description {
        v.optional("description", Some(desc), MAX_DESCRIPTION);
    }
    if let Some(Some(rate)) = input.default_rate {
        v.money("default_rate", rate);
    }
    if let Some(Some(code)) = &input.workers_comp_code {
        v.check(
            is_valid_comp_code(code),
            "workers_comp_code",
            "must be 1 to 10 digits",
        );
    }
    if input.flsa_exempt_eligible == Some(true)
        && let Some(basis) = input.default_pay_basis
    {
        exempt_requires_salary(&mut v, true, basis);
    }
    v.finish()
}

/// The exempt/salary rule against a fully merged record. Used by the store.
pub fn check_merged_exempt_rule(exempt: bool, basis: PayBasis) -> Result<()> {
    if exempt && basis != PayBasis::Salary {
        return Err(Error::Validation(vec![FieldError::new(
            "flsa_exempt_eligible",
            "exempt roles must be salaried",
        )]));
    }
    Ok(())
}

#[cfg(test)]
mod input_rules_tests {
    use super::*;
    use serde_json::{Value, json};

    fn base() -> Value {
        json!({"name": "Second Shooter", "default_pay_basis": "hourly", "eligibility": "both"})
    }

    #[test]
    fn unknown_fields_are_rejected() {
        let mut v = base();
        assert!(serde_json::from_value::<NewJobRole>(v.clone()).is_ok());
        v["salary"] = json!(1);
        assert!(serde_json::from_value::<NewJobRole>(v).is_err());
        assert!(serde_json::from_value::<UpdateJobRole>(json!({"name": "x"})).is_ok());
        assert!(serde_json::from_value::<UpdateJobRole>(json!({"salary": 1})).is_err());
    }

    #[test]
    fn optional_text_is_trimmed() {
        let mut v = base();
        v["description"] = json!("  ");
        v["workers_comp_code"] = json!(" 8810 ");
        let r: NewJobRole = serde_json::from_value(v).unwrap();
        assert_eq!(r.description, None);
        assert_eq!(r.workers_comp_code.as_deref(), Some("8810"));

        let u: UpdateJobRole =
            serde_json::from_value(json!({"description": " ", "workers_comp_code": " 8810 "}))
                .unwrap();
        assert_eq!(u.description, Some(None));
        assert_eq!(u.workers_comp_code, Some(Some("8810".into())));
    }

    #[test]
    fn default_rate_is_bounded_and_name_rejects_control_characters() {
        for (cents, ok) in [
            (0, true),
            (100_000_000, true),
            (100_000_001, false),
            (-1, false),
        ] {
            let mut v = base();
            v["default_rate"] = json!(cents);
            let r: NewJobRole = serde_json::from_value(v).unwrap();
            assert_eq!(validate_new_job_role(&r).is_ok(), ok, "{cents}");
        }

        let mut v = base();
        v["name"] = json!("Second\u{0}Shooter");
        let r: NewJobRole = serde_json::from_value(v).unwrap();
        let Err(Error::Validation(errs)) = validate_new_job_role(&r) else {
            panic!("expected validation error")
        };
        assert_eq!(errs[0].field, "name");
        assert_eq!(errs[0].message, "contains control characters");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn new_role() -> NewJobRole {
        NewJobRole {
            name: "Second Shooter".into(),
            description: Some("Assists the lead photographer".into()),
            default_pay_basis: PayBasis::PerEvent,
            default_rate: Some(Cents(15000)),
            eligibility: WorkerEligibility::Both,
            workers_comp_code: Some("8810".into()),
            eeo1_category: Some(Eeo1Category::Professionals),
            flsa_exempt_eligible: None,
        }
    }

    /// Field names of a validation error, in order.
    fn fields(r: Result<()>) -> Vec<String> {
        let Err(Error::Validation(errs)) = r else {
            panic!("expected validation error, got {r:?}")
        };
        errs.into_iter().map(|e| e.field).collect()
    }

    #[test]
    fn valid_role_passes() {
        assert!(validate_new_job_role(&new_role()).is_ok());
        let minimal = NewJobRole {
            description: None,
            default_rate: None,
            workers_comp_code: None,
            eeo1_category: None,
            ..new_role()
        };
        assert!(validate_new_job_role(&minimal).is_ok());
    }

    #[test]
    fn empty_name_rejected() {
        let r = NewJobRole {
            name: "  ".into(),
            ..new_role()
        };
        assert_eq!(fields(validate_new_job_role(&r)), ["name"]);
    }

    #[test]
    fn name_length_limit() {
        let ok = NewJobRole {
            name: "a".repeat(MAX_NAME),
            ..new_role()
        };
        assert!(validate_new_job_role(&ok).is_ok());
        let long = NewJobRole {
            name: "a".repeat(MAX_NAME + 1),
            ..new_role()
        };
        assert_eq!(fields(validate_new_job_role(&long)), ["name"]);
    }

    #[test]
    fn negative_rate_rejected() {
        let r = NewJobRole {
            default_rate: Some(Cents(-1)),
            ..new_role()
        };
        assert_eq!(fields(validate_new_job_role(&r)), ["default_rate"]);
        let zero = NewJobRole {
            default_rate: Some(Cents(0)),
            ..new_role()
        };
        assert!(validate_new_job_role(&zero).is_ok());
    }

    #[test]
    fn non_digit_comp_code_rejected() {
        for code in ["88a0", "", "12345678901", "8810 "] {
            let r = NewJobRole {
                workers_comp_code: Some(code.into()),
                ..new_role()
            };
            assert_eq!(
                fields(validate_new_job_role(&r)),
                ["workers_comp_code"],
                "code {code:?}"
            );
        }
    }

    #[test]
    fn exempt_hourly_rejected_and_exempt_salary_allowed() {
        let hourly = NewJobRole {
            default_pay_basis: PayBasis::Hourly,
            flsa_exempt_eligible: Some(true),
            ..new_role()
        };
        assert_eq!(
            fields(validate_new_job_role(&hourly)),
            ["flsa_exempt_eligible"]
        );
        let salary = NewJobRole {
            default_pay_basis: PayBasis::Salary,
            flsa_exempt_eligible: Some(true),
            ..new_role()
        };
        assert!(validate_new_job_role(&salary).is_ok());
    }

    #[test]
    fn bad_role_lists_every_field() {
        let r = NewJobRole {
            name: "".into(),
            default_rate: Some(Cents(-5)),
            workers_comp_code: Some("x".into()),
            default_pay_basis: PayBasis::Daily,
            flsa_exempt_eligible: Some(true),
            ..new_role()
        };
        assert_eq!(
            fields(validate_new_job_role(&r)),
            [
                "name",
                "default_rate",
                "workers_comp_code",
                "flsa_exempt_eligible"
            ]
        );
    }

    #[test]
    fn update_checks_only_present_fields() {
        assert!(validate_update_job_role(&UpdateJobRole::default()).is_ok());
        let bad_rate = UpdateJobRole {
            default_rate: Some(Some(Cents(-1))),
            ..Default::default()
        };
        assert_eq!(
            fields(validate_update_job_role(&bad_rate)),
            ["default_rate"]
        );
        let cleared = UpdateJobRole {
            default_rate: Some(None),
            workers_comp_code: Some(None),
            description: Some(None),
            ..Default::default()
        };
        assert!(validate_update_job_role(&cleared).is_ok());
        let exempt_hourly = UpdateJobRole {
            flsa_exempt_eligible: Some(true),
            default_pay_basis: Some(PayBasis::Hourly),
            ..Default::default()
        };
        assert_eq!(
            fields(validate_update_job_role(&exempt_hourly)),
            ["flsa_exempt_eligible"]
        );
    }

    #[test]
    fn merged_exempt_rule() {
        assert!(check_merged_exempt_rule(false, PayBasis::Hourly).is_ok());
        assert!(check_merged_exempt_rule(true, PayBasis::Salary).is_ok());
        assert_eq!(
            fields(check_merged_exempt_rule(true, PayBasis::Hourly)),
            ["flsa_exempt_eligible"]
        );
    }

    #[test]
    fn enum_strings_match_serde() {
        for b in [
            PayBasis::Hourly,
            PayBasis::PerEvent,
            PayBasis::PerShift,
            PayBasis::Daily,
            PayBasis::Salary,
            PayBasis::ProjectFee,
            PayBasis::PerUnit,
            PayBasis::Commission,
        ] {
            assert_eq!(
                serde_json::to_value(b).unwrap(),
                serde_json::Value::String(b.as_str().into())
            );
            assert_eq!(PayBasis::parse(b.as_str()), Some(b));
        }
        for e in [
            WorkerEligibility::Employees,
            WorkerEligibility::Contractors,
            WorkerEligibility::Both,
        ] {
            assert_eq!(
                serde_json::to_value(e).unwrap(),
                serde_json::Value::String(e.as_str().into())
            );
            assert_eq!(WorkerEligibility::parse(e.as_str()), Some(e));
        }
        for c in [
            Eeo1Category::ExecutiveSeniorOfficials,
            Eeo1Category::FirstMidOfficials,
            Eeo1Category::Professionals,
            Eeo1Category::Technicians,
            Eeo1Category::SalesWorkers,
            Eeo1Category::AdministrativeSupport,
            Eeo1Category::CraftWorkers,
            Eeo1Category::Operatives,
            Eeo1Category::LaborersHelpers,
            Eeo1Category::ServiceWorkers,
        ] {
            assert_eq!(
                serde_json::to_value(c).unwrap(),
                serde_json::Value::String(c.as_str().into())
            );
            assert_eq!(Eeo1Category::parse(c.as_str()), Some(c));
        }
    }

    #[test]
    fn update_distinguishes_null_from_absent() {
        let absent: UpdateJobRole = serde_json::from_str("{}").unwrap();
        assert_eq!(absent.default_rate, None);
        let cleared: UpdateJobRole = serde_json::from_str(r#"{"default_rate": null}"#).unwrap();
        assert_eq!(cleared.default_rate, Some(None));
        let set: UpdateJobRole = serde_json::from_str(r#"{"default_rate": 2500}"#).unwrap();
        assert_eq!(set.default_rate, Some(Some(Cents(2500))));
    }
}
