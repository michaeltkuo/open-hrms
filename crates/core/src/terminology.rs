//! Terminology overrides and starter kits (WP-508, v0.3–v0.5 design).
//!
//! An organization may rename the UI terms in `TERMS` (e.g. "Event" → "Wedding"). A starter kit
//! installs sector-neutral sample setup (roles, departments, custom fields, terms) for a demo.
use serde::{Deserialize, Serialize};

use crate::custom_fields::NewCustomFieldDef;
use crate::money::Cents;
use crate::roles::PayBasis;
use crate::validate::Validator;
use crate::{Error, FieldError, Result};

/// Terms the UI may rename: key → default singular and plural.
pub const TERMS: &[(&str, &str, &str)] = &[
    ("worker", "Worker", "Workers"),
    ("employee", "Employee", "Employees"),
    ("contractor", "Contractor", "Contractors"),
    ("event", "Event", "Events"),
    ("shift", "Shift", "Shifts"),
    ("job_role", "Job role", "Job roles"),
    ("department", "Department", "Departments"),
    ("work_location", "Work location", "Work locations"),
    ("legal_employer", "Legal employer", "Legal employers"),
    (
        "contracting_entity",
        "Contracting entity",
        "Contracting entities",
    ),
    ("manager", "Manager", "Managers"),
    ("offer", "Offer", "Offers"),
];

/// Longest accepted singular or plural term, in characters.
pub const MAX_TERM_LEN: usize = 40;

/// A term as the UI sees it: the override if the organization set one, otherwise the default.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Term {
    pub key: String,
    pub singular: String,
    pub plural: String,
    /// True when the organization overrides the default.
    pub custom: bool,
}

/// Input for `PUT /terms/{key}`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetTerm {
    pub singular: String,
    pub plural: String,
}

/// The default singular and plural for a known term key.
pub fn default_term(key: &str) -> Option<(&'static str, &'static str)> {
    TERMS
        .iter()
        .find(|(k, _, _)| *k == key)
        .map(|(_, s, p)| (*s, *p))
}

/// Fails with a validation error on `key` unless it is one of `TERMS`.
pub fn validate_term_key(key: &str) -> Result<()> {
    if default_term(key).is_some() {
        Ok(())
    } else {
        Err(Error::Validation(vec![FieldError::new(
            "key",
            "is not a renamable term",
        )]))
    }
}

/// Checks the key and that both forms are 1..=40 characters.
pub fn validate_set_term(key: &str, input: &SetTerm) -> Result<()> {
    validate_term_key(key)?;
    let mut v = Validator::new();
    v.required("singular", &input.singular, MAX_TERM_LEN);
    v.required("plural", &input.plural, MAX_TERM_LEN);
    v.finish()
}

/// Every term in `TERMS` order, with the organization's overrides applied. `overrides` holds
/// `(key, singular, plural)` rows; keys that are not in `TERMS` are ignored.
pub fn merge_terms(overrides: &[(String, String, String)]) -> Vec<Term> {
    TERMS
        .iter()
        .map(
            |(key, singular, plural)| match overrides.iter().find(|(k, _, _)| k == key) {
                Some((_, s, p)) => Term {
                    key: (*key).to_string(),
                    singular: s.clone(),
                    plural: p.clone(),
                    custom: true,
                },
                None => Term {
                    key: (*key).to_string(),
                    singular: (*singular).to_string(),
                    plural: (*plural).to_string(),
                    custom: false,
                },
            },
        )
        .collect()
}

/// A starter setup: sample roles, departments, custom fields and term renames.
#[derive(Debug, Clone)]
pub struct StarterKit {
    pub key: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    /// `(name, default pay basis, default rate)`.
    pub roles: Vec<(&'static str, PayBasis, Option<Cents>)>,
    pub departments: Vec<&'static str>,
    pub custom_fields: Vec<NewCustomFieldDef>,
    /// `(key, singular, plural)`; each key must be in `TERMS`.
    pub terms: Vec<(&'static str, &'static str, &'static str)>,
}

/// JSON view of a starter kit for `GET /starter-kits`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StarterKitSummary {
    pub key: String,
    pub name: String,
    pub description: String,
    pub roles: Vec<StarterRoleSummary>,
    pub departments: Vec<String>,
    pub custom_field_labels: Vec<String>,
    pub terms: Vec<StarterTermSummary>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StarterRoleSummary {
    pub name: String,
    pub default_pay_basis: PayBasis,
    pub default_rate: Option<Cents>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StarterTermSummary {
    pub key: String,
    pub singular: String,
    pub plural: String,
}

impl StarterKit {
    /// The serializable summary of this kit.
    pub fn summary(&self) -> StarterKitSummary {
        StarterKitSummary {
            key: self.key.to_string(),
            name: self.name.to_string(),
            description: self.description.to_string(),
            roles: self
                .roles
                .iter()
                .map(|(name, basis, rate)| StarterRoleSummary {
                    name: (*name).to_string(),
                    default_pay_basis: *basis,
                    default_rate: *rate,
                })
                .collect(),
            departments: self.departments.iter().map(|d| (*d).to_string()).collect(),
            custom_field_labels: self.custom_fields.iter().map(|f| f.label.clone()).collect(),
            terms: self
                .terms
                .iter()
                .map(|(k, s, p)| StarterTermSummary {
                    key: (*k).to_string(),
                    singular: (*s).to_string(),
                    plural: (*p).to_string(),
                })
                .collect(),
        }
    }
}

/// The built-in starter kits.
pub fn starter_kits() -> Vec<StarterKit> {
    vec![
        StarterKit {
            key: "events_studio",
            name: "Events studio",
            description: "Photography and video crews booked per event, with per-image editing.",
            roles: vec![
                ("Lead photographer", PayBasis::PerEvent, None),
                ("Second shooter", PayBasis::PerEvent, None),
                ("Editor", PayBasis::ProjectFee, None),
                ("Coordinator", PayBasis::Hourly, None),
            ],
            departments: vec![],
            custom_fields: vec![],
            terms: vec![("event", "Event", "Events")],
        },
        StarterKit {
            key: "retail_store",
            name: "Retail store",
            description: "Store floor staff paid hourly, with a salaried store manager.",
            roles: vec![
                ("Cashier", PayBasis::Hourly, None),
                ("Shift lead", PayBasis::Hourly, None),
                ("Store manager", PayBasis::Salary, None),
            ],
            departments: vec![],
            custom_fields: vec![],
            terms: vec![],
        },
        StarterKit {
            key: "professional_office",
            name: "Professional office",
            description: "A small office with salaried associates and hourly coordinators.",
            roles: vec![
                ("Associate", PayBasis::Salary, None),
                ("Coordinator", PayBasis::Hourly, None),
            ],
            departments: vec![],
            custom_fields: vec![],
            terms: vec![],
        },
    ]
}

/// The starter kit with this key, if any.
pub fn find_starter_kit(key: &str) -> Option<StarterKit> {
    starter_kits().into_iter().find(|k| k.key == key)
}

/// Counts returned by `POST /starter-kits/{key}/install`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StarterKitInstall {
    pub key: String,
    pub roles_created: usize,
    pub roles_skipped: usize,
    pub departments_created: usize,
    pub departments_skipped: usize,
    pub custom_fields_created: usize,
    pub custom_fields_skipped: usize,
    pub terms_set: usize,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(s: &str, p: &str) -> SetTerm {
        SetTerm {
            singular: s.into(),
            plural: p.into(),
        }
    }

    #[test]
    fn default_terms_are_known_and_unique() {
        assert_eq!(default_term("event"), Some(("Event", "Events")));
        assert_eq!(default_term("nope"), None);
        let mut keys: Vec<_> = TERMS.iter().map(|t| t.0).collect();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), TERMS.len());
    }

    #[test]
    fn unknown_key_is_a_validation_error() {
        assert!(matches!(
            validate_term_key("planet"),
            Err(Error::Validation(f)) if f[0].field == "key"
        ));
        assert!(validate_term_key("shift").is_ok());
    }

    #[test]
    fn term_forms_are_one_to_forty_characters() {
        let ok = |s: &str, p: &str| validate_set_term("event", &set(s, p)).is_ok();
        assert!(ok("Wedding", "Weddings"));
        assert!(ok(&"x".repeat(40), &"y".repeat(40)));
        assert!(!ok("", "Weddings"));
        assert!(!ok("   ", "Weddings"));
        assert!(!ok("Wedding", &"y".repeat(41)));
    }

    #[test]
    fn merge_applies_overrides_only_where_given() {
        let overrides = vec![("event".to_string(), "Wedding".into(), "Weddings".into())];
        let terms = merge_terms(&overrides);
        assert_eq!(terms.len(), TERMS.len());
        let event = terms.iter().find(|t| t.key == "event").unwrap();
        assert_eq!(event.singular, "Wedding");
        assert!(event.custom);
        let shift = terms.iter().find(|t| t.key == "shift").unwrap();
        assert_eq!(shift.singular, "Shift");
        assert!(!shift.custom);
    }

    #[test]
    fn starter_kits_use_known_terms_and_unique_role_names() {
        let kits = starter_kits();
        assert_eq!(kits.len(), 3);
        for kit in &kits {
            for (key, _, _) in &kit.terms {
                assert!(default_term(key).is_some(), "{} uses {key}", kit.key);
            }
            let mut names: Vec<_> = kit.roles.iter().map(|r| r.0.to_lowercase()).collect();
            names.sort();
            names.dedup();
            assert_eq!(names.len(), kit.roles.len(), "{}", kit.key);
        }
        let studio = find_starter_kit("events_studio").unwrap();
        assert_eq!(studio.roles.len(), 4);
        assert_eq!(studio.roles[0].1, PayBasis::PerEvent);
        assert_eq!(studio.roles[2].1, PayBasis::ProjectFee);
        assert!(find_starter_kit("missing").is_none());
    }

    #[test]
    fn summary_lists_roles_and_terms() {
        let s = find_starter_kit("events_studio").unwrap().summary();
        assert_eq!(s.key, "events_studio");
        assert_eq!(s.roles[0].name, "Lead photographer");
        assert_eq!(s.roles[0].default_pay_basis, PayBasis::PerEvent);
        assert_eq!(s.terms[0].key, "event");
    }
}
