//! Hierarchical departments (PRD §6.1, ORG-3). A department may have a parent department.
//! Sibling-name uniqueness and parent existence need storage, so they are checked in `hrms_store`.
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::Result;
use crate::serde_util::{double_option, trimmed_double_opt, trimmed_opt};
use crate::validate::Validator;

/// A team or unit inside the organization.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Department {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub name: String,
    /// Short code such as "OPS" or "FIN-2". Unique per organization when present.
    pub code: Option<String>,
    pub parent_id: Option<Uuid>,
    pub active: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewDepartment {
    pub name: String,
    #[serde(default, deserialize_with = "trimmed_opt")]
    pub code: Option<String>,
    pub parent_id: Option<Uuid>,
}

/// Input for updating a department. Absent leaves a field as is; `null` clears `code` or `parent_id`
/// (WP-113).
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct UpdateDepartment {
    pub name: Option<String>,
    #[serde(default, deserialize_with = "trimmed_double_opt")]
    pub code: Option<Option<String>>,
    #[serde(default, deserialize_with = "double_option")]
    pub parent_id: Option<Option<Uuid>>,
    pub active: Option<bool>,
}

/// True when making `new_parent` the parent of `id` would create a cycle.
///
/// `parent_of` returns the parent of a department, or `None` for a root.
/// Walks up from `new_parent`; a cycle exists if the walk reaches `id`
/// (or if `new_parent` is `id` itself). The walk also stops on any repeat,
/// so bad data already in the table cannot loop forever.
pub fn would_create_cycle(
    id: Uuid,
    new_parent: Uuid,
    parent_of: impl Fn(Uuid) -> Option<Uuid>,
) -> bool {
    if new_parent == id {
        return true;
    }
    let mut seen = std::collections::HashSet::new();
    let mut current = Some(new_parent);
    while let Some(node) = current {
        if node == id {
            return true;
        }
        if !seen.insert(node) {
            return false;
        }
        current = parent_of(node);
    }
    false
}

/// Validates a department code: 1 to 20 characters, letters, digits, `-` and `_` only.
fn check_code(v: &mut Validator, field: &str, code: &str) {
    let ok = !code.is_empty()
        && code.chars().count() <= 20
        && code
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    v.check(ok, field, "must be 1 to 20 letters, digits, '-' or '_'");
}

pub fn validate_new_department(input: &NewDepartment) -> Result<()> {
    let mut v = Validator::new();
    v.required("name", &input.name, 100);
    if let Some(code) = &input.code {
        check_code(&mut v, "code", code);
    }
    v.finish()
}

pub fn validate_update_department(input: &UpdateDepartment) -> Result<()> {
    let mut v = Validator::new();
    if let Some(name) = &input.name {
        v.required("name", name, 100);
    }
    if let Some(Some(code)) = &input.code {
        check_code(&mut v, "code", code);
    }
    v.finish()
}

#[cfg(test)]
mod input_rules_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn unknown_fields_are_rejected() {
        assert!(serde_json::from_value::<NewDepartment>(json!({"name": "Ops"})).is_ok());
        assert!(
            serde_json::from_value::<NewDepartment>(json!({"name": "Ops", "budget": 1})).is_err()
        );
        assert!(serde_json::from_value::<UpdateDepartment>(json!({"active": false})).is_ok());
        assert!(serde_json::from_value::<UpdateDepartment>(json!({"budget": 1})).is_err());
    }

    #[test]
    fn code_is_trimmed_before_it_is_checked() {
        let d: NewDepartment =
            serde_json::from_value(json!({"name": "Ops", "code": " OPS "})).unwrap();
        assert_eq!(d.code.as_deref(), Some("OPS"));
        assert!(validate_new_department(&d).is_ok());

        let blank: NewDepartment =
            serde_json::from_value(json!({"name": "Ops", "code": "   "})).unwrap();
        assert_eq!(blank.code, None);
        let u: UpdateDepartment = serde_json::from_value(json!({"code": " "})).unwrap();
        assert_eq!(u.code, Some(None));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Error;
    use std::collections::HashMap;

    fn id(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    /// Parent lookup table from (child, parent) pairs.
    fn tree(pairs: &[(Uuid, Uuid)]) -> HashMap<Uuid, Uuid> {
        pairs.iter().copied().collect()
    }

    #[test]
    fn cycle_detection() {
        let (root, mid, leaf, other) = (id(1), id(2), id(3), id(4));
        // root <- mid <- leaf
        let parents = tree(&[(mid, root), (leaf, mid)]);
        let parent_of = |x| parents.get(&x).copied();

        // Self-parenting.
        assert!(would_create_cycle(root, root, parent_of));
        // Direct: making `leaf` the parent of `mid` would loop mid -> leaf -> mid.
        assert!(would_create_cycle(mid, leaf, parent_of));
        // Deep: making `leaf` the parent of `root` loops through the whole chain.
        assert!(would_create_cycle(root, leaf, parent_of));
        // None: an unrelated department may be the parent.
        assert!(!would_create_cycle(other, leaf, parent_of));
        // None: moving `leaf` under `root` is fine (no loop).
        assert!(!would_create_cycle(leaf, root, parent_of));
        // A root department has no parent chain to walk.
        let no_parents = tree(&[]);
        assert!(!would_create_cycle(other, root, |x| no_parents
            .get(&x)
            .copied()));
    }

    #[test]
    fn cycle_walk_terminates_on_corrupt_data() {
        // a -> b -> a already in the data; the walk must still return.
        let (a, b, c) = (id(1), id(2), id(3));
        let parents = tree(&[(a, b), (b, a)]);
        assert!(!would_create_cycle(c, a, |x| parents.get(&x).copied()));
    }

    #[test]
    fn name_and_code_rules() {
        let ok = NewDepartment {
            name: "Operations".into(),
            code: Some("OPS-2_a".into()),
            parent_id: None,
        };
        assert!(validate_new_department(&ok).is_ok());

        let bad = NewDepartment {
            name: "  ".into(),
            code: Some("bad code!".into()),
            parent_id: None,
        };
        let Err(Error::Validation(errs)) = validate_new_department(&bad) else {
            panic!()
        };
        let fields: Vec<_> = errs.iter().map(|e| e.field.as_str()).collect();
        assert_eq!(fields, ["name", "code"]);

        let long = NewDepartment {
            name: "x".repeat(101),
            code: Some("x".repeat(21)),
            parent_id: None,
        };
        assert!(validate_new_department(&long).is_err());

        let empty_code = NewDepartment {
            name: "Ops".into(),
            code: Some(String::new()),
            parent_id: None,
        };
        assert!(validate_new_department(&empty_code).is_err());
    }

    #[test]
    fn null_clears_code_and_parent() {
        let u: UpdateDepartment =
            serde_json::from_str(r#"{"code": null, "parent_id": null}"#).unwrap();
        assert_eq!(u.code, Some(None));
        assert_eq!(u.parent_id, Some(None));
        let absent: UpdateDepartment = serde_json::from_str("{}").unwrap();
        assert_eq!(absent.code, None);
        assert_eq!(absent.parent_id, None);
    }

    #[test]
    fn update_rules() {
        assert!(validate_update_department(&UpdateDepartment::default()).is_ok());
        assert!(
            validate_update_department(&UpdateDepartment {
                code: Some(None),
                ..Default::default()
            })
            .is_ok(),
            "clearing a code is allowed"
        );
        let Err(Error::Validation(errs)) = validate_update_department(&UpdateDepartment {
            name: Some(String::new()),
            code: Some(Some("a b".into())),
            ..Default::default()
        }) else {
            panic!()
        };
        assert_eq!(errs.len(), 2);
    }
}
