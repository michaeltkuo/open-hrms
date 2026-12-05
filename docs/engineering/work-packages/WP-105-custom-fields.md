# WP-105 Custom field definitions

**Milestone:** v0.1 · **PRD:** §6.1 ORG-5 · **Depends on:** WP-000 · **Agent:** builder (haiku)

Admins define extra fields on records. This WP builds the definitions and a pure validator
for values. Wiring the validator into workers is done at integration (not here).

## Files you own
- `crates/core/src/custom_fields.rs`
- `crates/store/migrations/0006_custom_fields.sql`
- `crates/store/src/custom_fields.rs`
- `crates/api/src/routes/custom_fields.rs`

## Domain (`hrms_core::custom_fields`)
```rust
pub enum CustomEntity { Worker, Event, Shift, Agreement }               // snake_case
pub enum FieldType { Text, Number, Date, Select, Link, Boolean }        // snake_case

pub struct CustomFieldDef {
    pub id, pub organization_id: Uuid,
    pub entity: CustomEntity,
    pub key: String,          // ^[a-z][a-z0-9_]{0,39}$, unique per (org, entity); immutable after create
    pub label: String,        // required ≤100
    pub field_type: FieldType,// immutable after create
    pub options: Vec<String>, // Select only: 1–100 unique non-empty options ≤100 chars each; empty for other types
    pub required: bool,
    pub help_text: Option<String>, // ≤300
    pub position: i64,        // display order, default = max+1 within entity
    pub active: bool,
    pub created_at, pub updated_at,
}
pub struct NewCustomFieldDef { entity, key, label, field_type, options: Option<Vec<String>>, required: Option<bool>, help_text, position: Option<i64> }
pub struct UpdateCustomFieldDef { label, options, required, help_text: Option<Option<String>>, position, active }

/// Validates a record's values against the active definitions for that entity.
/// - unknown keys → error on that key ("unknown field")
/// - required + missing/null → "is required"
/// - Text: string ≤2000; Number: JSON number; Date: string "YYYY-MM-DD" (parse with chrono);
///   Select: string in options; Link: string starting with http:// or https://; Boolean: JSON bool
/// Field names in errors are `custom_fields.<key>`.
pub fn validate_values(defs: &[CustomFieldDef], values: &serde_json::Map<String, serde_json::Value>) -> Result<()>;
```

## Storage
Table `custom_field_defs` (options stored as JSON array TEXT). Unique `(organization_id, entity, key)`.
Service fns (read `OrgRead`, write `OrgWrite`, audit `"custom_field_def"`): `create_custom_field`,
`get_custom_field`, `list_custom_fields(store, actor, entity: Option<CustomEntity>, include_inactive)`,
`update_custom_field`. Also `pub async fn active_defs_for(store, organization_id, entity) -> Result<Vec<CustomFieldDef>>`
(no permission check; used internally by other services).
Changing `options` on a Select must keep every existing option or return `Error::Conflict` ("options can only be added")
in v0.1, since stored values may use them.

## API
`GET /custom-fields?entity=worker&include_inactive=`, `POST /custom-fields`, `GET /custom-fields/{id}`, `PATCH /custom-fields/{id}`.
PATCH containing `key` or `field_type` → 422.

## Tests (minimum)
core: table-driven `validate_values` covering every type, required, unknown key, inactive defs ignored.
store: CRUD + audit, duplicate key → Conflict, select option removal → Conflict, ordering by position.
api: 201/409/422.

## Done when
`cargo test --workspace` and `cargo clippy --workspace -- -D warnings` pass, and only the files above changed.
