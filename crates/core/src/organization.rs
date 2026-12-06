//! REFERENCE SLICE (WP-000). Legal employers and work locations (PRD §6.1, ORG-1, ORG-2).
//!
//! Copy this module's shape for new domain areas:
//! entity struct → `New*` input → `Update*` input (all fields optional) → `validate_*` fns → tests.
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::Result;
use crate::serde_util::{trimmed_double_opt, trimmed_opt};
use crate::validate::{Validator, is_us_state};

/// A legal entity that employs people (has its own EIN).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LegalEmployer {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub name: String,
    /// Federal Employer Identification Number, formatted "12-3456789". Not secret (appears on W-2s).
    pub ein: Option<String>,
    pub address: Address,
    pub active: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Address {
    pub line1: String,
    #[serde(default, deserialize_with = "trimmed_opt")]
    pub line2: Option<String>,
    pub city: String,
    /// Two-letter state code, e.g. "FL".
    pub state: String,
    pub postal_code: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewLegalEmployer {
    pub name: String,
    #[serde(default, deserialize_with = "trimmed_opt")]
    pub ein: Option<String>,
    pub address: Address,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct UpdateLegalEmployer {
    pub name: Option<String>,
    #[serde(default, deserialize_with = "trimmed_double_opt")]
    pub ein: Option<Option<String>>,
    pub address: Option<Address>,
    pub active: Option<bool>,
}

/// A place where work happens. Its state decides which rules apply (PRD principle 3).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkLocation {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub legal_employer_id: Uuid,
    pub name: String,
    pub address: Address,
    /// IANA time zone, e.g. "America/New_York". Used for workweek and pay-day boundaries.
    pub time_zone: String,
    pub active: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewWorkLocation {
    pub legal_employer_id: Uuid,
    pub name: String,
    pub address: Address,
    pub time_zone: String,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct UpdateWorkLocation {
    pub name: Option<String>,
    pub address: Option<Address>,
    pub time_zone: Option<String>,
    pub active: Option<bool>,
}

/// "12-3456789"
pub fn is_valid_ein(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 10
        && b[2] == b'-'
        && b.iter()
            .enumerate()
            .all(|(i, c)| i == 2 || c.is_ascii_digit())
}

/// v1 accepts the US time zones only.
pub const US_TIME_ZONES: &[&str] = &[
    "America/New_York",
    "America/Chicago",
    "America/Denver",
    "America/Phoenix",
    "America/Los_Angeles",
    "America/Anchorage",
    "Pacific/Honolulu",
    "America/Puerto_Rico",
    "America/Detroit",
    "America/Indiana/Indianapolis",
    "America/Boise",
];

pub fn validate_address(v: &mut Validator, prefix: &str, a: &Address) {
    v.required(&format!("{prefix}.line1"), &a.line1, 200);
    v.optional(&format!("{prefix}.line2"), a.line2.as_deref(), 200);
    v.required(&format!("{prefix}.city"), &a.city, 100);
    v.check(
        is_us_state(&a.state),
        &format!("{prefix}.state"),
        "must be a two-letter US state code",
    );
    let zip_ok = {
        let z = a.postal_code.as_bytes();
        (z.len() == 5 && z.iter().all(u8::is_ascii_digit))
            || (z.len() == 10
                && z[5] == b'-'
                && z.iter()
                    .enumerate()
                    .all(|(i, c)| i == 5 || c.is_ascii_digit()))
    };
    v.check(
        zip_ok,
        &format!("{prefix}.postal_code"),
        "must be a ZIP code like 32801 or 32801-1234",
    );
}

pub fn validate_new_legal_employer(input: &NewLegalEmployer) -> Result<()> {
    let mut v = Validator::new();
    v.required("name", &input.name, 200);
    if let Some(ein) = &input.ein {
        v.check(is_valid_ein(ein), "ein", "must look like 12-3456789");
    }
    validate_address(&mut v, "address", &input.address);
    v.finish()
}

pub fn validate_update_legal_employer(input: &UpdateLegalEmployer) -> Result<()> {
    let mut v = Validator::new();
    if let Some(name) = &input.name {
        v.required("name", name, 200);
    }
    if let Some(Some(ein)) = &input.ein {
        v.check(is_valid_ein(ein), "ein", "must look like 12-3456789");
    }
    if let Some(a) = &input.address {
        validate_address(&mut v, "address", a);
    }
    v.finish()
}

pub fn validate_new_work_location(input: &NewWorkLocation) -> Result<()> {
    let mut v = Validator::new();
    v.required("name", &input.name, 200);
    validate_address(&mut v, "address", &input.address);
    v.check(
        US_TIME_ZONES.contains(&input.time_zone.as_str()),
        "time_zone",
        "must be a supported US IANA time zone",
    );
    v.finish()
}

pub fn validate_update_work_location(input: &UpdateWorkLocation) -> Result<()> {
    let mut v = Validator::new();
    if let Some(name) = &input.name {
        v.required("name", name, 200);
    }
    if let Some(a) = &input.address {
        validate_address(&mut v, "address", a);
    }
    if let Some(tz) = &input.time_zone {
        v.check(
            US_TIME_ZONES.contains(&tz.as_str()),
            "time_zone",
            "must be a supported US IANA time zone",
        );
    }
    v.finish()
}

#[cfg(test)]
mod input_rules_tests {
    use super::*;
    use serde_json::{Value, json};

    const EMPLOYER_ID: &str = "00000000-0000-0000-0000-000000000001";

    fn address_json() -> Value {
        json!({"line1": "1 Main St", "city": "Orlando", "state": "FL", "postal_code": "32801"})
    }

    #[test]
    fn unknown_fields_are_rejected() {
        let mut employer = json!({"name": "Studio LLC", "address": address_json()});
        assert!(serde_json::from_value::<NewLegalEmployer>(employer.clone()).is_ok());
        employer["salary"] = json!(1);
        assert!(serde_json::from_value::<NewLegalEmployer>(employer).is_err());
        assert!(serde_json::from_value::<UpdateLegalEmployer>(json!({"active": true})).is_ok());
        assert!(serde_json::from_value::<UpdateLegalEmployer>(json!({"salary": 1})).is_err());

        let mut location = json!({
            "legal_employer_id": EMPLOYER_ID,
            "name": "HQ",
            "address": address_json(),
            "time_zone": "America/New_York"
        });
        assert!(serde_json::from_value::<NewWorkLocation>(location.clone()).is_ok());
        location["salary"] = json!(1);
        assert!(serde_json::from_value::<NewWorkLocation>(location).is_err());
        assert!(serde_json::from_value::<UpdateWorkLocation>(json!({"salary": 1})).is_err());

        let mut address = address_json();
        address["extra"] = json!(1);
        assert!(serde_json::from_value::<Address>(address).is_err());
    }

    #[test]
    fn optional_text_is_trimmed_and_blank_becomes_none() {
        let mut address = address_json();
        address["line2"] = json!("   ");
        let e: NewLegalEmployer = serde_json::from_value(json!({
            "name": "Studio LLC",
            "ein": "  12-3456789 ",
            "address": address
        }))
        .unwrap();
        assert_eq!(e.ein.as_deref(), Some("12-3456789"));
        assert_eq!(e.address.line2, None);

        let clear: UpdateLegalEmployer = serde_json::from_value(json!({"ein": "  "})).unwrap();
        assert_eq!(clear.ein, Some(None));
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

    #[test]
    fn ein_format() {
        assert!(is_valid_ein("12-3456789"));
        assert!(!is_valid_ein("123456789"));
        assert!(!is_valid_ein("12-34567a9"));
    }

    #[test]
    fn valid_employer_passes() {
        let e = NewLegalEmployer {
            name: "Studio LLC".into(),
            ein: Some("12-3456789".into()),
            address: addr(),
        };
        assert!(validate_new_legal_employer(&e).is_ok());
    }

    #[test]
    fn bad_employer_lists_every_field() {
        let e = NewLegalEmployer {
            name: " ".into(),
            ein: Some("bad".into()),
            address: Address {
                state: "XX".into(),
                postal_code: "1".into(),
                ..addr()
            },
        };
        let Err(Error::Validation(errs)) = validate_new_legal_employer(&e) else {
            panic!()
        };
        let fields: Vec<_> = errs.iter().map(|e| e.field.as_str()).collect();
        assert_eq!(
            fields,
            ["name", "ein", "address.state", "address.postal_code"]
        );
    }

    #[test]
    fn location_time_zone_checked() {
        let l = NewWorkLocation {
            legal_employer_id: Uuid::nil(),
            name: "HQ".into(),
            address: addr(),
            time_zone: "Europe/Paris".into(),
        };
        assert!(validate_new_work_location(&l).is_err());
    }

    #[test]
    fn update_ein_null_clears_and_absent_keeps() {
        let clear: UpdateLegalEmployer = serde_json::from_str(r#"{"ein": null}"#).unwrap();
        assert_eq!(clear.ein, Some(None));
        let keep: UpdateLegalEmployer = serde_json::from_str("{}").unwrap();
        assert_eq!(keep.ein, None);
    }
}
