//! WP-211: onboarding form definitions and answer validation. Pure data and functions; no I/O.
//!
//! A form is a list of field definitions. Answers are a JSON object checked against it. The forms
//! are data-entry records for the admin to key into the government system; they are not filed forms.
//! Tax ID (SSN/TIN) is never collected on a form: the portal asks for it through the sensitive store.
use chrono::NaiveDate;
use serde::Serialize;
use serde_json::{Map, Value};

use crate::validate::MAX_MONEY_CENTS;
use crate::workers::{aba_checksum_ok, is_valid_ssn};
use crate::{Error, FieldError, Result};

/// The type of value a field accepts. Money is whole cents (an integer), never a float.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "type", content = "options", rename_all = "snake_case")]
pub enum FieldKind {
    Text,
    Date,
    Choice(&'static [&'static str]),
    Money,
    Integer,
    Bool,
    Ssn,
}

/// One question on a form.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct FormField {
    /// Key in the answers object. Stable.
    pub key: &'static str,
    pub label: &'static str,
    pub kind: FieldKind,
    pub required: bool,
    pub help: &'static str,
}

/// A form: its fields and, when the person signs it, the attestation they agree to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct FormDef {
    pub key: &'static str,
    pub title: &'static str,
    pub fields: &'static [FormField],
    pub attestation: Option<&'static str>,
}

const W4_ATTESTATION: &str = "Under penalties of perjury, I declare that this certificate, to the best of my knowledge and belief, is true, correct, and complete.";
const G4_ATTESTATION: &str = "Under penalties of perjury, I declare that this certificate, to the best of my knowledge and belief, is true, correct, and complete.";
const W9_ATTESTATION: &str = "Under penalties of perjury, I certify that the number shown on this form is my correct taxpayer identification number and that I am not subject to backup withholding.";
const I9_ATTESTATION: &str = "I am aware that federal law provides for imprisonment and/or fines for false statements, or the use of false documents, in connection with the completion of this form. I attest, under penalty of perjury, that this information is true and correct.";

const PERSONAL_INFO_FIELDS: &[FormField] = &[
    text("legal_first_name", "Legal first name", true, ""),
    text("legal_last_name", "Legal last name", true, ""),
    text("preferred_name", "Preferred name", false, ""),
    text("phone", "Phone", true, ""),
    text("address_line1", "Address line 1", true, ""),
    text("address_line2", "Address line 2", false, ""),
    text("city", "City", true, ""),
    text("state", "State", true, "Two-letter code, e.g. FL"),
    text("postal_code", "ZIP code", true, ""),
];

const EMERGENCY_CONTACT_FIELDS: &[FormField] = &[
    text("name", "Contact name", true, ""),
    text("relationship", "Relationship", true, ""),
    text("phone", "Phone", true, ""),
    text("email", "Email", false, ""),
];

const W4_FIELDS: &[FormField] = &[
    choice(
        "filing_status",
        "Filing status",
        &["single", "married_jointly", "head_of_household"],
        true,
        "Step 1(c) of the W-4",
    ),
    boolean(
        "multiple_jobs",
        "Multiple jobs or spouse works",
        true,
        "Step 2(c)",
    ),
    money(
        "dependents_amount",
        "Claim dependents amount (cents)",
        true,
        "Step 3, in cents",
    ),
    money(
        "other_income",
        "Other income not from jobs (cents)",
        true,
        "Step 4(a), in cents",
    ),
    money(
        "deductions",
        "Deductions other than standard (cents)",
        true,
        "Step 4(b), in cents",
    ),
    money(
        "extra_withholding",
        "Extra withholding per pay period (cents)",
        true,
        "Step 4(c), in cents",
    ),
    boolean(
        "exempt",
        "Exempt from federal withholding",
        true,
        "Step 4(c)",
    ),
];

const G4_FIELDS: &[FormField] = &[
    choice(
        "marital_status",
        "Marital status",
        &[
            "single",
            "married_filing_joint_both_working",
            "married_filing_joint_one_working",
            "married_filing_separate",
            "head_of_household",
        ],
        true,
        "Form G-4",
    ),
    integer(
        "dependent_allowances",
        "Dependent allowances",
        true,
        "Form G-4",
    ),
    integer(
        "additional_allowances",
        "Additional allowances",
        true,
        "Form G-4",
    ),
    money(
        "additional_withholding",
        "Additional withholding per pay period (cents)",
        true,
        "Form G-4, in cents",
    ),
    boolean(
        "exempt",
        "Exempt from Georgia withholding",
        true,
        "Form G-4",
    ),
];

const W9_FIELDS: &[FormField] = &[
    text("name", "Name", true, "As shown on your income tax return"),
    text("business_name", "Business name", false, ""),
    choice(
        "tax_classification",
        "Federal tax classification",
        &[
            "individual",
            "c_corporation",
            "s_corporation",
            "partnership",
            "trust_estate",
            "llc_c",
            "llc_s",
            "llc_p",
            "other",
        ],
        true,
        "",
    ),
    text("address_line1", "Address", true, ""),
    text("city", "City", true, ""),
    text("state", "State", true, "Two-letter code"),
    text("postal_code", "ZIP code", true, ""),
    text("exempt_payee_code", "Exempt payee code", false, ""),
];

const I9_SECTION1_FIELDS: &[FormField] = &[
    text("last_name", "Last name (family name)", true, ""),
    text("first_name", "First name (given name)", true, ""),
    text("middle_initial", "Middle initial", false, ""),
    text("other_last_names", "Other last names used", false, ""),
    text("address_line1", "Address", true, ""),
    text("city", "City", true, ""),
    text("state", "State", true, ""),
    text("postal_code", "ZIP code", true, ""),
    date("date_of_birth", "Date of birth", true, ""),
    text("email", "Email", false, ""),
    text("phone", "Phone", false, ""),
    choice(
        "citizenship",
        "Citizenship or immigration status",
        &[
            "citizen",
            "noncitizen_national",
            "permanent_resident",
            "authorized_alien",
        ],
        true,
        "",
    ),
    text(
        "uscis_number",
        "USCIS or alien registration number",
        false,
        "Permanent residents and authorized aliens",
    ),
    date(
        "work_authorization_expires",
        "Work authorization expiration",
        false,
        "Authorized aliens only",
    ),
];

const DIRECT_DEPOSIT_FIELDS: &[FormField] = &[
    text(
        "bank_routing",
        "Bank routing number",
        true,
        "9 digits (ABA)",
    ),
    text(
        "bank_account",
        "Bank account number",
        true,
        "4 to 17 digits",
    ),
    choice(
        "account_type",
        "Account type",
        &["checking", "savings"],
        true,
        "",
    ),
];

const I9_SECTION2_FIELDS: &[FormField] = &[
    text("document_title", "Document title", true, ""),
    text("issuing_authority", "Issuing authority", true, ""),
    text("document_number", "Document number", true, ""),
    date("expiration_date", "Document expiration date", false, ""),
    date(
        "first_day_of_employment",
        "First day of employment",
        true,
        "",
    ),
    text("reviewer_name", "Reviewer name", true, ""),
];

const EVERIFY_FIELDS: &[FormField] = &[
    text("case_number", "Case number", true, ""),
    choice(
        "result",
        "Result",
        &[
            "employment_authorized",
            "tentative_nonconfirmation",
            "final_nonconfirmation",
            "closed",
        ],
        true,
        "",
    ),
];

const NEW_HIRE_REPORT_FIELDS: &[FormField] = &[
    date("submitted_on", "Date submitted", true, ""),
    text("confirmation", "Confirmation number", false, ""),
];

/// Every form, in a stable order. Keys are fixed (WP-211).
static FORMS: &[FormDef] = &[
    FormDef {
        key: "personal_info",
        title: "Personal information",
        fields: PERSONAL_INFO_FIELDS,
        attestation: None,
    },
    FormDef {
        key: "emergency_contact",
        title: "Emergency contact",
        fields: EMERGENCY_CONTACT_FIELDS,
        attestation: None,
    },
    FormDef {
        key: "w4",
        title: "Federal tax withholding (W-4)",
        fields: W4_FIELDS,
        attestation: Some(W4_ATTESTATION),
    },
    FormDef {
        key: "g4",
        title: "Georgia withholding (G-4)",
        fields: G4_FIELDS,
        attestation: Some(G4_ATTESTATION),
    },
    FormDef {
        key: "w9",
        title: "Taxpayer identification (W-9)",
        fields: W9_FIELDS,
        attestation: Some(W9_ATTESTATION),
    },
    FormDef {
        key: "i9_section1",
        title: "Form I-9, Section 1",
        fields: I9_SECTION1_FIELDS,
        attestation: Some(I9_ATTESTATION),
    },
    FormDef {
        key: "direct_deposit",
        title: "Direct deposit authorization",
        fields: DIRECT_DEPOSIT_FIELDS,
        attestation: None,
    },
    FormDef {
        key: "i9_section2",
        title: "Form I-9, Section 2 (employer)",
        fields: I9_SECTION2_FIELDS,
        attestation: None,
    },
    FormDef {
        key: "everify",
        title: "E-Verify case (employer)",
        fields: EVERIFY_FIELDS,
        attestation: None,
    },
    FormDef {
        key: "new_hire_report",
        title: "State new-hire report (employer)",
        fields: NEW_HIRE_REPORT_FIELDS,
        attestation: None,
    },
];

const fn text(
    key: &'static str,
    label: &'static str,
    required: bool,
    help: &'static str,
) -> FormField {
    FormField {
        key,
        label,
        kind: FieldKind::Text,
        required,
        help,
    }
}
const fn date(
    key: &'static str,
    label: &'static str,
    required: bool,
    help: &'static str,
) -> FormField {
    FormField {
        key,
        label,
        kind: FieldKind::Date,
        required,
        help,
    }
}
const fn choice(
    key: &'static str,
    label: &'static str,
    options: &'static [&'static str],
    required: bool,
    help: &'static str,
) -> FormField {
    FormField {
        key,
        label,
        kind: FieldKind::Choice(options),
        required,
        help,
    }
}
const fn money(
    key: &'static str,
    label: &'static str,
    required: bool,
    help: &'static str,
) -> FormField {
    FormField {
        key,
        label,
        kind: FieldKind::Money,
        required,
        help,
    }
}
const fn integer(
    key: &'static str,
    label: &'static str,
    required: bool,
    help: &'static str,
) -> FormField {
    FormField {
        key,
        label,
        kind: FieldKind::Integer,
        required,
        help,
    }
}
const fn boolean(
    key: &'static str,
    label: &'static str,
    required: bool,
    help: &'static str,
) -> FormField {
    FormField {
        key,
        label,
        kind: FieldKind::Bool,
        required,
        help,
    }
}

/// The form with this key, if one exists.
pub fn form(key: &str) -> Option<&'static FormDef> {
    FORMS.iter().find(|f| f.key == key)
}

/// Every form definition.
pub fn all_forms() -> &'static [FormDef] {
    FORMS
}

/// Checks an answers object against a form. Unknown keys fail, missing required keys fail, and each
/// value must match its field kind. JSON `null` counts as absent.
pub fn validate_answers(def: &FormDef, answers: &Map<String, Value>) -> Result<()> {
    let mut errors = Vec::new();
    for key in answers.keys() {
        if !def.fields.iter().any(|f| f.key == key) {
            errors.push(FieldError::new(key, "is not a field of this form"));
        }
    }
    for field in def.fields {
        match answers.get(field.key) {
            None | Some(Value::Null) => {
                if field.required {
                    errors.push(FieldError::new(field.key, "is required"));
                }
            }
            Some(value) => {
                if let Some(message) = check_value(def.key, field, value) {
                    errors.push(FieldError::new(field.key, message));
                }
            }
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(Error::Validation(errors))
    }
}

/// The problem with one value, or `None` when it is acceptable.
fn check_value(form_key: &str, field: &FormField, value: &Value) -> Option<&'static str> {
    match field.kind {
        FieldKind::Text => {
            let Some(s) = value.as_str() else {
                return Some("must be text");
            };
            if s.trim().is_empty() {
                return Some("is required");
            }
            if s.chars().count() > 200 {
                return Some("must be at most 200 characters");
            }
            if s.chars().any(|c| c.is_control()) {
                return Some("contains control characters");
            }
            // Bank details: the routing number needs a valid ABA check digit, the account 4 to 17 digits.
            if form_key == "direct_deposit" && field.key == "bank_routing" && !aba_checksum_ok(s) {
                return Some("must be a 9-digit routing number with a valid check digit");
            }
            if form_key == "direct_deposit" && field.key == "bank_account" {
                let digits = s.len();
                if !(4..=17).contains(&digits) || !s.bytes().all(|b| b.is_ascii_digit()) {
                    return Some("must be 4 to 17 digits");
                }
            }
            None
        }
        FieldKind::Date => {
            let Some(s) = value.as_str() else {
                return Some("must be a date like 2026-01-31");
            };
            match NaiveDate::parse_from_str(s, "%Y-%m-%d") {
                Ok(d) if (1900..=2100).contains(&chrono::Datelike::year(&d)) => None,
                Ok(_) => Some("must be between 1900 and 2100"),
                Err(_) => Some("must be a date like 2026-01-31"),
            }
        }
        FieldKind::Choice(options) => match value.as_str() {
            Some(s) if options.contains(&s) => None,
            _ => Some("is not one of the listed options"),
        },
        FieldKind::Money => match value.as_i64() {
            Some(c) if (0..=MAX_MONEY_CENTS).contains(&c) => None,
            _ => Some("must be a whole number of cents from 0 to 100000000"),
        },
        FieldKind::Integer => match value.as_i64() {
            Some(n) if (0..=100_000).contains(&n) => None,
            _ => Some("must be a whole number from 0 to 100000"),
        },
        FieldKind::Bool => match value.as_bool() {
            Some(_) => None,
            None => Some("must be true or false"),
        },
        FieldKind::Ssn => match value.as_str() {
            Some(s) if is_valid_ssn(s) => None,
            _ => Some("must look like 123-45-6789"),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn answers(v: Value) -> Map<String, Value> {
        v.as_object().cloned().unwrap()
    }

    #[test]
    fn every_form_key_is_unique_and_findable() {
        let keys: Vec<&str> = all_forms().iter().map(|f| f.key).collect();
        let mut sorted = keys.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), keys.len(), "duplicate form keys");
        for k in keys {
            assert!(form(k).is_some());
        }
        assert!(form("nope").is_none());
    }

    #[test]
    fn attestation_forms() {
        for k in ["w4", "g4", "w9", "i9_section1"] {
            assert!(
                form(k).unwrap().attestation.is_some(),
                "{k} needs attestation"
            );
        }
        assert!(form("personal_info").unwrap().attestation.is_none());
    }

    #[test]
    fn w4_accepts_a_complete_answer_set() {
        let def = form("w4").unwrap();
        let a = answers(json!({
            "filing_status": "single",
            "multiple_jobs": false,
            "dependents_amount": 0,
            "other_income": 0,
            "deductions": 0,
            "extra_withholding": 1500,
            "exempt": false
        }));
        assert!(validate_answers(def, &a).is_ok());
    }

    #[test]
    fn unknown_missing_and_wrong_types_fail() {
        let def = form("w4").unwrap();
        let Err(Error::Validation(errs)) = validate_answers(
            def,
            &answers(json!({
                "filing_status": "widow",
                "multiple_jobs": "yes",
                "extra_withholding": 12.5,
                "surprise": 1
            })),
        ) else {
            panic!("expected validation errors")
        };
        let fields: Vec<&str> = errs.iter().map(|e| e.field.as_str()).collect();
        assert!(fields.contains(&"surprise"));
        assert!(fields.contains(&"filing_status"));
        assert!(fields.contains(&"multiple_jobs"));
        assert!(fields.contains(&"extra_withholding"));
        assert!(fields.contains(&"dependents_amount"), "missing required");
    }

    #[test]
    fn null_counts_as_absent() {
        let def = form("personal_info").unwrap();
        let mut a = answers(json!({
            "legal_first_name": "Ana", "legal_last_name": "Diaz", "phone": "555",
            "address_line1": "1 Main", "city": "Orlando", "state": "FL", "postal_code": "32801"
        }));
        a.insert("preferred_name".into(), Value::Null);
        a.insert("address_line2".into(), Value::Null);
        assert!(validate_answers(def, &a).is_ok());
        a.insert("city".into(), Value::Null);
        assert!(validate_answers(def, &a).is_err());
    }

    #[test]
    fn direct_deposit_bank_rules() {
        let def = form("direct_deposit").unwrap();
        let good = |routing: &str, account: &str| {
            validate_answers(
                def,
                &answers(json!({
                    "bank_routing": routing, "bank_account": account, "account_type": "checking"
                })),
            )
        };
        assert!(good("021000021", "12345678").is_ok());
        assert!(good("021000022", "12345678").is_err(), "bad check digit");
        assert!(good("021000021", "123").is_err(), "account too short");
        assert!(good("021000021", "12ab5678").is_err(), "account not digits");
    }

    #[test]
    fn date_and_choice_rules() {
        let def = form("i9_section1").unwrap();
        let base = json!({
            "last_name": "Diaz", "first_name": "Ana", "address_line1": "1 Main", "city": "Orlando",
            "state": "FL", "postal_code": "32801", "citizenship": "citizen"
        });
        let mut ok = answers(base.clone());
        ok.insert("date_of_birth".into(), json!("1990-02-28"));
        assert!(validate_answers(def, &ok).is_ok());
        ok.insert("date_of_birth".into(), json!("1990-02-30"));
        assert!(validate_answers(def, &ok).is_err());
        ok.insert("date_of_birth".into(), json!("1990-02-28"));
        ok.insert("citizenship".into(), json!("alien"));
        assert!(validate_answers(def, &ok).is_err());
    }

    #[test]
    fn ssn_kind_shape() {
        assert!(is_valid_ssn("123-45-6789"));
        let field = FormField {
            key: "ssn",
            label: "SSN",
            kind: FieldKind::Ssn,
            required: true,
            help: "",
        };
        assert!(check_value("test", &field, &json!("123-45-6789")).is_none());
        assert!(check_value("test", &field, &json!("123456789")).is_some());
    }
}
