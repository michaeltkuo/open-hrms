//! Custom field definitions (PRD §6.1 ORG-5). Admins add extra fields to records.
//!
//! This module holds the definitions, their input rules and a pure validator for
//! record values. Persistence and services live in `hrms_store::custom_fields`.
use std::collections::HashSet;

use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use uuid::Uuid;

use crate::Result;
use crate::serde_util::{trimmed_double_opt, trimmed_opt};
use crate::validate::Validator;

/// Maximum length of a field label, in characters.
pub const MAX_LABEL: usize = 100;
/// Maximum length of help text, in characters.
pub const MAX_HELP_TEXT: usize = 300;
/// Maximum number of options on a select field.
pub const MAX_OPTIONS: usize = 100;
/// Maximum length of one select option, in characters.
pub const MAX_OPTION_LEN: usize = 100;
/// Maximum length of a text value, in characters.
pub const MAX_TEXT_VALUE: usize = 2000;

/// The kinds of record that can carry custom fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CustomEntity {
    Worker,
    Event,
    Shift,
    Agreement,
}

impl CustomEntity {
    /// The stored and API spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            CustomEntity::Worker => "worker",
            CustomEntity::Event => "event",
            CustomEntity::Shift => "shift",
            CustomEntity::Agreement => "agreement",
        }
    }

    /// Parses the stored and API spelling.
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "worker" => CustomEntity::Worker,
            "event" => CustomEntity::Event,
            "shift" => CustomEntity::Shift,
            "agreement" => CustomEntity::Agreement,
            _ => return None,
        })
    }
}

/// The value type of a custom field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldType {
    Text,
    Number,
    Date,
    Select,
    Link,
    Boolean,
}

impl FieldType {
    /// The stored and API spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            FieldType::Text => "text",
            FieldType::Number => "number",
            FieldType::Date => "date",
            FieldType::Select => "select",
            FieldType::Link => "link",
            FieldType::Boolean => "boolean",
        }
    }

    /// Parses the stored and API spelling.
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "text" => FieldType::Text,
            "number" => FieldType::Number,
            "date" => FieldType::Date,
            "select" => FieldType::Select,
            "link" => FieldType::Link,
            "boolean" => FieldType::Boolean,
            _ => return None,
        })
    }
}

/// A custom field definition as stored and returned by the API.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CustomFieldDef {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub entity: CustomEntity,
    /// Machine name, `^[a-z][a-z0-9_]{0,39}$`. Unique per (organization, entity). Immutable.
    pub key: String,
    pub label: String,
    /// Immutable after create.
    pub field_type: FieldType,
    /// Select only: the allowed values. Empty for every other type.
    pub options: Vec<String>,
    pub required: bool,
    pub help_text: Option<String>,
    /// Display order within the entity. Defaults to max + 1 at create.
    pub position: i64,
    pub active: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Field names of the built-in worker record (`Worker` and its sensitive data). A custom field
/// key may not reuse one of these.
const WORKER_BUILTIN_FIELDS: &[&str] = &[
    "id",
    "organization_id",
    "legal_first_name",
    "legal_middle_name",
    "legal_last_name",
    "preferred_name",
    "email",
    "phone",
    "address",
    "custom_fields",
    "worker_type",
    "status",
    "legal_employer_id",
    "home_location_id",
    "department_id",
    "manager_id",
    "flsa_status",
    "contractor_entity",
    "business_name",
    "start_date",
    "end_date",
    "tin_last4",
    "created_at",
    "updated_at",
    "tin",
    "tin_type",
    "date_of_birth",
    "bank_routing",
    "bank_account",
];

/// True when `key` is the name of a built-in field of `entity`.
pub fn is_builtin_key(entity: CustomEntity, key: &str) -> bool {
    match entity {
        CustomEntity::Worker => WORKER_BUILTIN_FIELDS.contains(&key),
        CustomEntity::Event | CustomEntity::Shift | CustomEntity::Agreement => false,
    }
}

/// Input for creating a custom field definition.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewCustomFieldDef {
    pub entity: CustomEntity,
    pub key: String,
    pub label: String,
    pub field_type: FieldType,
    /// Required for `select`, must be absent or empty for every other type.
    pub options: Option<Vec<String>>,
    /// Defaults to `false`.
    pub required: Option<bool>,
    #[serde(default, deserialize_with = "trimmed_opt")]
    pub help_text: Option<String>,
    /// Defaults to max + 1 within the entity.
    pub position: Option<i64>,
}

/// Input for changing a custom field definition. `key` and `field_type` are not
/// accepted here; the API rejects them.
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct UpdateCustomFieldDef {
    pub label: Option<String>,
    /// Select only. May add options but not remove any (stored values may use them).
    pub options: Option<Vec<String>>,
    pub required: Option<bool>,
    /// `Some(None)` clears the help text.
    #[serde(default, deserialize_with = "trimmed_double_opt")]
    pub help_text: Option<Option<String>>,
    pub position: Option<i64>,
    pub active: Option<bool>,
}

/// `^[a-z][a-z0-9_]{0,39}$`
pub fn is_valid_key(s: &str) -> bool {
    let b = s.as_bytes();
    (1..=40).contains(&b.len())
        && b[0].is_ascii_lowercase()
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_')
}

/// Options must be 1 to 100 unique, non-empty values of at most 100 characters.
fn check_options(v: &mut Validator, options: &[String]) {
    if options.is_empty() || options.len() > MAX_OPTIONS {
        v.error("options", "must have between 1 and 100 options");
        return;
    }
    let mut seen = HashSet::new();
    for o in options {
        let t = o.trim();
        if t.is_empty() {
            v.error("options", "options cannot be empty");
        } else if t.chars().count() > MAX_OPTION_LEN {
            v.error("options", "each option must be at most 100 characters");
        } else if !seen.insert(t) {
            v.error("options", "options must be unique");
        }
    }
}

/// Validates the create input. Every field error is reported at once.
pub fn validate_new_custom_field(input: &NewCustomFieldDef) -> Result<()> {
    let mut v = Validator::new();
    v.check(
        is_valid_key(&input.key),
        "key",
        "must be 1-40 characters: a-z, 0-9 or _, starting with a letter",
    );
    v.check(
        !is_builtin_key(input.entity, &input.key),
        "key",
        "is a built-in field",
    );
    v.required("label", &input.label, MAX_LABEL);
    match (input.field_type, &input.options) {
        (FieldType::Select, None) => v.error("options", "is required for select fields"),
        (FieldType::Select, Some(o)) => check_options(&mut v, o),
        (_, Some(o)) if !o.is_empty() => v.error("options", "only select fields can have options"),
        _ => {}
    }
    if let Some(h) = &input.help_text {
        v.optional("help_text", Some(h.trim()), MAX_HELP_TEXT);
    }
    if let Some(p) = input.position {
        v.check(p >= 0, "position", "must be 0 or more");
    }
    v.finish()
}

/// Validates the update input against the field's (immutable) type.
pub fn validate_update_custom_field(
    input: &UpdateCustomFieldDef,
    field_type: FieldType,
) -> Result<()> {
    let mut v = Validator::new();
    if let Some(label) = &input.label {
        v.required("label", label, MAX_LABEL);
    }
    if let Some(options) = &input.options {
        if field_type == FieldType::Select {
            check_options(&mut v, options);
        } else if !options.is_empty() {
            v.error("options", "only select fields can have options");
        }
    }
    if let Some(Some(h)) = &input.help_text {
        v.optional("help_text", Some(h.trim()), MAX_HELP_TEXT);
    }
    if let Some(p) = input.position {
        v.check(p >= 0, "position", "must be 0 or more");
    }
    v.finish()
}

/// Checks one present, non-null value against its definition.
fn check_value(v: &mut Validator, field: &str, def: &CustomFieldDef, value: &Value) {
    match def.field_type {
        FieldType::Text => match value.as_str() {
            Some(s) if s.chars().any(char::is_control) => {
                v.error(field, "contains control characters");
            }
            Some(s) if s.chars().count() <= MAX_TEXT_VALUE => {}
            Some(_) => v.error(
                field,
                &format!("must be at most {MAX_TEXT_VALUE} characters"),
            ),
            None => v.error(field, "must be text"),
        },
        FieldType::Number => v.check(value.is_number(), field, "must be a number"),
        FieldType::Date => {
            let parsed = value
                .as_str()
                .filter(|s| s.len() == 10)
                .and_then(|s| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok());
            match parsed {
                Some(d) => v.date(field, d),
                None => v.error(field, "must be a date like 2026-01-31"),
            }
        }
        FieldType::Select => {
            let ok = value
                .as_str()
                .is_some_and(|s| def.options.iter().any(|o| o == s));
            v.check(ok, field, "must be one of the listed options");
        }
        FieldType::Link => match value.as_str() {
            Some(s) => v.url(field, s),
            None => v.error(field, "must be an http or https URL"),
        },
        FieldType::Boolean => v.check(value.is_boolean(), field, "must be true or false"),
    }
}

/// True when a value counts as "no value": JSON null, or text that is blank once trimmed.
fn is_blank(def: &CustomFieldDef, value: &Value) -> bool {
    value.is_null()
        || (def.field_type == FieldType::Text
            && value.as_str().is_some_and(|s| s.trim().is_empty()))
}

/// Validates a record's custom values against the definitions for its entity.
///
/// `defs` is every definition for the entity, active and inactive, or only the active ones (create).
/// A key with no definition at all is an "unknown field" error. A key whose definition is inactive is
/// kept without validation (WP-113). Null and blank text count as absent, and only active required
/// fields are enforced. Field names in errors are `custom_fields.<key>`.
pub fn validate_values(defs: &[CustomFieldDef], values: &Map<String, Value>) -> Result<()> {
    let mut v = Validator::new();
    for key in values.keys() {
        if !defs.iter().any(|d| &d.key == key) {
            v.error(&format!("custom_fields.{key}"), "unknown field");
        }
    }
    for def in defs.iter().filter(|d| d.active) {
        let field = format!("custom_fields.{}", def.key);
        match values.get(&def.key) {
            Some(value) if !is_blank(def, value) => check_value(&mut v, &field, def, value),
            _ if def.required => v.error(&field, "is required"),
            _ => {}
        }
    }
    v.finish()
}

/// Validates a PATCH of custom values against the stored values (WP-113).
///
/// Only keys present in `patch` are checked. A JSON null removes a value, so a null for an active
/// required field fails with "is required". A key of an inactive definition may only be sent with the
/// value it already has, otherwise "field is inactive". Required fields missing from `existing` do not
/// fail a PATCH.
pub fn validate_patch(
    defs: &[CustomFieldDef],
    existing: &Map<String, Value>,
    patch: &Map<String, Value>,
) -> Result<()> {
    let mut v = Validator::new();
    for (key, value) in patch {
        let field = format!("custom_fields.{key}");
        let Some(def) = defs.iter().find(|d| &d.key == key) else {
            v.error(&field, "unknown field");
            continue;
        };
        if !def.active {
            let same = match existing.get(key).filter(|x| !x.is_null()) {
                Some(stored) => stored == value,
                None => value.is_null(),
            };
            v.check(same, &field, "field is inactive");
        } else if is_blank(def, value) {
            if def.required {
                v.error(&field, "is required");
            }
        } else {
            check_value(&mut v, &field, def, value);
        }
    }
    v.finish()
}

/// Applies a PATCH to stored values: a key with JSON null is removed, any other key replaces.
pub fn merge_values(
    existing: &Map<String, Value>,
    patch: &Map<String, Value>,
) -> Map<String, Value> {
    let mut out = existing.clone();
    for (key, value) in patch {
        if value.is_null() {
            out.remove(key);
        } else {
            out.insert(key.clone(), value.clone());
        }
    }
    out
}

#[cfg(test)]
mod input_rules_tests {
    use super::*;
    use crate::Error;
    use chrono::Utc;
    use serde_json::{Value, json};

    fn def(key: &str, field_type: FieldType) -> CustomFieldDef {
        CustomFieldDef {
            id: Uuid::nil(),
            organization_id: Uuid::nil(),
            entity: CustomEntity::Worker,
            key: key.into(),
            label: key.into(),
            field_type,
            options: Vec::new(),
            required: false,
            help_text: None,
            position: 0,
            active: true,
            created_at: Utc::now(),
            updated_at: Utc::now(),
        }
    }

    /// True when one custom value of the given type passes validation.
    fn value_ok(field_type: FieldType, value: Value) -> bool {
        let values = json!({ "f": value }).as_object().unwrap().clone();
        validate_values(&[def("f", field_type)], &values).is_ok()
    }

    #[test]
    fn unknown_fields_are_rejected() {
        let mut v = json!({"entity": "worker", "key": "nickname", "label": "Nickname", "field_type": "text"});
        assert!(serde_json::from_value::<NewCustomFieldDef>(v.clone()).is_ok());
        v["salary"] = json!(1);
        assert!(serde_json::from_value::<NewCustomFieldDef>(v).is_err());
        assert!(serde_json::from_value::<UpdateCustomFieldDef>(json!({"label": "x"})).is_ok());
        assert!(serde_json::from_value::<UpdateCustomFieldDef>(json!({"key": "other"})).is_err());
    }

    #[test]
    fn help_text_is_trimmed_and_null_clears_it() {
        let blank: NewCustomFieldDef = serde_json::from_value(json!({
            "entity": "worker", "key": "nickname", "label": "Nickname",
            "field_type": "text", "help_text": "   "
        }))
        .unwrap();
        assert_eq!(blank.help_text, None);

        let set: UpdateCustomFieldDef =
            serde_json::from_value(json!({"help_text": " Shown to HR "})).unwrap();
        assert_eq!(set.help_text, Some(Some("Shown to HR".into())));
        let clear: UpdateCustomFieldDef =
            serde_json::from_value(json!({"help_text": null})).unwrap();
        assert_eq!(clear.help_text, Some(None));
    }

    #[test]
    fn built_in_worker_fields_cannot_be_custom_keys() {
        assert!(is_builtin_key(CustomEntity::Worker, "email"));
        assert!(is_builtin_key(CustomEntity::Worker, "bank_account"));
        assert!(!is_builtin_key(CustomEntity::Worker, "nickname"));
        assert!(!is_builtin_key(CustomEntity::Event, "email"));

        let input = NewCustomFieldDef {
            entity: CustomEntity::Worker,
            key: "email".into(),
            label: "Email".into(),
            field_type: FieldType::Text,
            options: None,
            required: None,
            help_text: None,
            position: None,
        };
        let Err(Error::Validation(errs)) = validate_new_custom_field(&input) else {
            panic!("expected validation error")
        };
        assert_eq!(errs.len(), 1);
        assert_eq!(errs[0].field, "key");
        assert_eq!(errs[0].message, "is a built-in field");
    }

    #[test]
    fn position_must_not_be_negative() {
        let input: NewCustomFieldDef = serde_json::from_value(json!({
            "entity": "worker", "key": "nickname", "label": "Nickname",
            "field_type": "text", "position": -1
        }))
        .unwrap();
        let Err(Error::Validation(errs)) = validate_new_custom_field(&input) else {
            panic!("expected validation error")
        };
        assert_eq!(errs[0].field, "position");

        let upd: UpdateCustomFieldDef = serde_json::from_value(json!({"position": -1})).unwrap();
        assert!(validate_update_custom_field(&upd, FieldType::Text).is_err());
    }

    #[test]
    fn link_values_use_the_url_rules() {
        assert!(value_ok(FieldType::Link, json!("https://localhost:8080/x")));
        assert!(value_ok(FieldType::Link, json!("https://example.com")));
        assert!(!value_ok(FieldType::Link, json!("https://nodot")));
        assert!(!value_ok(FieldType::Link, json!("https://")));
    }

    #[test]
    fn date_values_must_be_between_1900_and_2100() {
        assert!(value_ok(FieldType::Date, json!("1900-01-01")));
        assert!(!value_ok(FieldType::Date, json!("1899-12-31")));
        assert!(!value_ok(FieldType::Date, json!("2101-01-01")));
    }

    #[test]
    fn text_values_reject_control_characters() {
        assert!(value_ok(FieldType::Text, json!("plain text")));
        assert!(!value_ok(FieldType::Text, json!("bad\u{0}value")));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Error;
    use chrono::Utc;
    use serde_json::json;

    fn def(
        key: &str,
        field_type: FieldType,
        required: bool,
        active: bool,
        options: &[&str],
    ) -> CustomFieldDef {
        CustomFieldDef {
            id: Uuid::nil(),
            organization_id: Uuid::nil(),
            entity: CustomEntity::Worker,
            key: key.into(),
            label: key.into(),
            field_type,
            options: options.iter().map(|s| s.to_string()).collect(),
            required,
            help_text: None,
            position: 1,
            active,
            created_at: Utc::now(),
            updated_at: Utc::now(),
        }
    }

    fn values(v: Value) -> Map<String, Value> {
        let Value::Object(m) = v else {
            panic!("not an object")
        };
        m
    }

    fn new_field(
        key: &str,
        field_type: FieldType,
        options: Option<Vec<&str>>,
    ) -> NewCustomFieldDef {
        NewCustomFieldDef {
            entity: CustomEntity::Worker,
            key: key.into(),
            label: "Label".into(),
            field_type,
            options: options.map(|o| o.iter().map(|s| s.to_string()).collect()),
            required: None,
            help_text: None,
            position: None,
        }
    }

    fn fields_of(r: Result<()>) -> Vec<String> {
        match r {
            Err(Error::Validation(errs)) => errs.into_iter().map(|e| e.field).collect(),
            other => panic!("expected validation error, got {other:?}"),
        }
    }

    #[test]
    fn key_rules() {
        let forty = "a".repeat(40);
        let forty_one = "a".repeat(41);
        let cases = [
            ("a", true),
            ("shirt_size_2", true),
            (forty.as_str(), true),
            (forty_one.as_str(), false),
            ("", false),
            ("1abc", false),
            ("Abc", false),
            ("ab-c", false),
            ("ab c", false),
        ];
        for (key, ok) in cases {
            assert_eq!(is_valid_key(key), ok, "key {key:?}");
        }
    }

    #[test]
    fn new_field_select_needs_options() {
        assert!(
            validate_new_custom_field(&new_field("color", FieldType::Select, Some(vec!["red"])))
                .is_ok()
        );
        assert_eq!(
            fields_of(validate_new_custom_field(&new_field(
                "color",
                FieldType::Select,
                None
            ))),
            ["options"]
        );
        assert_eq!(
            fields_of(validate_new_custom_field(&new_field(
                "color",
                FieldType::Select,
                Some(vec![])
            ))),
            ["options"]
        );
        assert_eq!(
            fields_of(validate_new_custom_field(&new_field(
                "color",
                FieldType::Select,
                Some(vec!["red", " red "])
            ))),
            ["options"]
        );
        assert_eq!(
            fields_of(validate_new_custom_field(&new_field(
                "color",
                FieldType::Select,
                Some(vec!["  "])
            ))),
            ["options"]
        );
        let too_many: Vec<String> = (0..=MAX_OPTIONS).map(|i| format!("o{i}")).collect();
        let mut f = new_field("color", FieldType::Select, None);
        f.options = Some(too_many);
        assert_eq!(fields_of(validate_new_custom_field(&f)), ["options"]);
    }

    #[test]
    fn new_field_other_types_reject_options() {
        assert!(validate_new_custom_field(&new_field("n", FieldType::Text, None)).is_ok());
        assert!(validate_new_custom_field(&new_field("n", FieldType::Text, Some(vec![]))).is_ok());
        assert_eq!(
            fields_of(validate_new_custom_field(&new_field(
                "n",
                FieldType::Number,
                Some(vec!["x"])
            ))),
            ["options"]
        );
    }

    #[test]
    fn new_field_lists_every_bad_field() {
        let mut f = new_field("Bad Key", FieldType::Text, None);
        f.label = " ".into();
        f.help_text = Some("x".repeat(301));
        assert_eq!(
            fields_of(validate_new_custom_field(&f)),
            ["key", "label", "help_text"]
        );
    }

    #[test]
    fn update_rules() {
        let ok = UpdateCustomFieldDef {
            label: Some("New".into()),
            ..Default::default()
        };
        assert!(validate_update_custom_field(&ok, FieldType::Text).is_ok());
        let blank = UpdateCustomFieldDef {
            label: Some(" ".into()),
            ..Default::default()
        };
        assert_eq!(
            fields_of(validate_update_custom_field(&blank, FieldType::Text)),
            ["label"]
        );
        let opts = UpdateCustomFieldDef {
            options: Some(vec!["a".into()]),
            ..Default::default()
        };
        assert!(validate_update_custom_field(&opts, FieldType::Select).is_ok());
        assert_eq!(
            fields_of(validate_update_custom_field(&opts, FieldType::Text)),
            ["options"]
        );
        let clear_help = UpdateCustomFieldDef {
            help_text: Some(None),
            ..Default::default()
        };
        assert!(validate_update_custom_field(&clear_help, FieldType::Text).is_ok());
        let long_help = UpdateCustomFieldDef {
            help_text: Some(Some("x".repeat(301))),
            ..Default::default()
        };
        assert_eq!(
            fields_of(validate_update_custom_field(&long_help, FieldType::Text)),
            ["help_text"]
        );
    }

    #[test]
    fn value_rules_by_type() {
        let cases: &[(FieldType, Value, bool)] = &[
            (FieldType::Text, json!("hello"), true),
            (FieldType::Text, json!(""), true),
            (FieldType::Text, json!(5), false),
            (FieldType::Text, json!("x".repeat(2001)), false),
            (FieldType::Number, json!(3.5), true),
            (FieldType::Number, json!(-2), true),
            (FieldType::Number, json!("3.5"), false),
            (FieldType::Date, json!("2026-01-31"), true),
            (FieldType::Date, json!("2026-02-30"), false),
            (FieldType::Date, json!("2026-1-05"), false),
            (FieldType::Date, json!("01/31/2026"), false),
            (FieldType::Date, json!(20260131), false),
            (FieldType::Select, json!("red"), true),
            (FieldType::Select, json!("pink"), false),
            (FieldType::Select, json!(1), false),
            (FieldType::Link, json!("https://example.com/x"), true),
            (FieldType::Link, json!("http://example.com"), true),
            (FieldType::Link, json!("example.com"), false),
            (FieldType::Link, json!("ftp://example.com"), false),
            (FieldType::Boolean, json!(true), true),
            (FieldType::Boolean, json!(false), true),
            (FieldType::Boolean, json!("yes"), false),
        ];
        for (field_type, value, ok) in cases {
            let d = def("f", *field_type, false, true, &["red", "blue"]);
            let m = values(json!({ "f": value }));
            assert_eq!(
                validate_values(&[d], &m).is_ok(),
                *ok,
                "{field_type:?} with {value}"
            );
        }
    }

    #[test]
    fn required_and_null_handling() {
        let req = def("badge", FieldType::Text, true, true, &[]);
        assert_eq!(
            fields_of(validate_values(
                std::slice::from_ref(&req),
                &values(json!({}))
            )),
            ["custom_fields.badge"]
        );
        assert_eq!(
            fields_of(validate_values(
                std::slice::from_ref(&req),
                &values(json!({ "badge": null }))
            )),
            ["custom_fields.badge"]
        );
        assert!(validate_values(&[req], &values(json!({ "badge": "A1" }))).is_ok());

        let opt = def("note", FieldType::Text, false, true, &[]);
        assert!(validate_values(&[opt], &values(json!({ "note": null }))).is_ok());
    }

    #[test]
    fn unknown_key_is_an_error() {
        let d = def("note", FieldType::Text, false, true, &[]);
        let r = validate_values(&[d], &values(json!({ "note": "x", "other": 1 })));
        assert_eq!(fields_of(r), ["custom_fields.other"]);
    }

    #[test]
    fn inactive_definitions_are_kept_not_validated() {
        let inactive_required = def("old", FieldType::Text, true, false, &[]);
        let defs = std::slice::from_ref(&inactive_required);
        // Not enforced when missing.
        assert!(validate_values(defs, &values(json!({}))).is_ok());
        // A stored value of any shape is kept, not validated.
        assert!(validate_values(defs, &values(json!({ "old": 42 }))).is_ok());
        // A key with no definition at all is still an error.
        assert_eq!(
            fields_of(validate_values(defs, &values(json!({ "gone": "x" })))),
            ["custom_fields.gone"]
        );
    }

    #[test]
    fn blank_text_counts_as_missing_when_required() {
        let req = def("badge", FieldType::Text, true, true, &[]);
        assert_eq!(
            fields_of(validate_values(
                std::slice::from_ref(&req),
                &values(json!({ "badge": "   " }))
            )),
            ["custom_fields.badge"]
        );
        let opt = def("note", FieldType::Text, false, true, &[]);
        assert!(validate_values(&[opt], &values(json!({ "note": "  " }))).is_ok());
    }

    #[test]
    fn merge_removes_null_and_replaces_others() {
        let existing = values(json!({ "a": 1, "b": "x", "c": true }));
        let patch = values(json!({ "b": "y", "c": null, "d": 4 }));
        assert_eq!(
            merge_values(&existing, &patch),
            values(json!({ "a": 1, "b": "y", "d": 4 }))
        );
        // Untouched keys are kept; an empty patch changes nothing.
        assert_eq!(merge_values(&existing, &Map::new()), existing);
    }

    #[test]
    fn patch_checks_only_present_keys() {
        let req = def("badge", FieldType::Text, true, true, &[]);
        let opt = def("note", FieldType::Text, false, true, &[]);
        let defs = [req, opt];
        let existing = values(json!({ "badge": "A1", "note": "n" }));
        // Missing required fields do not fail a PATCH.
        assert!(validate_patch(&defs, &existing, &values(json!({ "note": "m" }))).is_ok());
        // A null for an active required field fails.
        assert_eq!(
            fields_of(validate_patch(
                &defs,
                &existing,
                &values(json!({ "badge": null }))
            )),
            ["custom_fields.badge"]
        );
        // A null for an optional field removes it, so it passes.
        assert!(validate_patch(&defs, &existing, &values(json!({ "note": null }))).is_ok());
        // Values are still type-checked.
        let num = [def("n", FieldType::Number, false, true, &[])];
        assert_eq!(
            fields_of(validate_patch(
                &num,
                &Map::new(),
                &values(json!({ "n": "x" }))
            )),
            ["custom_fields.n"]
        );
    }

    #[test]
    fn patch_on_inactive_field_must_keep_its_value() {
        let old = def("old", FieldType::Text, true, false, &[]);
        let defs = [old];
        let existing = values(json!({ "old": "x" }));
        assert!(validate_patch(&defs, &existing, &values(json!({ "old": "x" }))).is_ok());
        assert_eq!(
            fields_of(validate_patch(
                &defs,
                &existing,
                &values(json!({ "old": "y" }))
            )),
            ["custom_fields.old"]
        );
        assert_eq!(
            fields_of(validate_patch(
                &defs,
                &existing,
                &values(json!({ "old": null }))
            )),
            ["custom_fields.old"]
        );
        // Nothing stored and null sent: nothing to change.
        assert!(validate_patch(&defs, &Map::new(), &values(json!({ "old": null }))).is_ok());
        assert_eq!(
            fields_of(validate_patch(
                &defs,
                &Map::new(),
                &values(json!({ "zz": 1 }))
            )),
            ["custom_fields.zz"]
        );
    }

    #[test]
    fn all_errors_are_reported_together() {
        let defs = [
            def("a", FieldType::Number, true, true, &[]),
            def("b", FieldType::Boolean, false, true, &[]),
        ];
        let r = validate_values(&defs, &values(json!({ "b": "no", "zz": 1 })));
        assert_eq!(
            fields_of(r),
            ["custom_fields.zz", "custom_fields.a", "custom_fields.b"]
        );
    }
}
