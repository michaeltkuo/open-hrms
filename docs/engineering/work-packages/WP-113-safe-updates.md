# WP-113: Safe partial updates and reference checks

Findings F7, F8, F9, F10 in `../findings/2026-12-v0.1-trial.md`. Read them first.
Runs after WP-112 is merged (both touch `crates/store/src/workers.rs`, different functions).

## Files you own
- `crates/core/src/workers.rs`: `UpdateWorkerProfile`, `SensitiveData`, new `SensitivePatch`, their validators
- `crates/core/src/custom_fields.rs`: new fn `merge_values` (below) and `validate_values` changes
- `crates/core/src/departments.rs`
- `crates/store/src/workers.rs`: `check_refs`, `validate_custom_fields`, `update_worker_profile`, `create_worker`'s
  call to `check_refs`, the sensitive-data fns. Callers of `check_refs` in `preview_employment_change` must pass
  the new argument.
- `crates/store/src/departments.rs`
- `crates/store/src/organization.rs`: `create_work_location` / `update_work_location` employer check only
- `crates/api/src/routes/workers.rs`
- `crates/api/src/routes/departments.rs`: tests only

## 1. Custom fields merge (F7)
Core, `custom_fields.rs`:
```rust
/// Applies a PATCH to stored values: a key with JSON null is removed, any other key replaces.
pub fn merge_values(existing: &Map<String, Value>, patch: &Map<String, Value>) -> Map<String, Value>
```
`validate_values(defs, values)` keeps its signature but changes rules:
- keys of **inactive** definitions are not an error (pass `defs` = all definitions for the entity, active and
  inactive; treat inactive ones as "keep, don't validate");
- keys with no definition at all → error `"unknown field"` (as today);
- text values are trimmed before the required check; whitespace-only fails `required`.
Add `pub fn validate_patch(defs, existing, patch) -> Result<()>`: validates only keys present in `patch`; a
`null` for a **required active** field → error `"is required"`; a value for an **inactive** field must equal the
existing value (else error `"field is inactive"`). Required fields missing from `existing` do **not** fail a PATCH.

Store, `update_worker_profile`: when `input.custom_fields` is `Some(patch)`, call `validate_patch` with all defs
(change `validate_custom_fields` / `active_defs_for` usage to load all defs for the entity: add a private query
in `workers.rs` if `crate::custom_fields` has no all-defs fn; do not edit `crates/store/src/custom_fields.rs`),
then `after.custom_fields = merge_values(&before.custom_fields, &patch)`. `create_worker` keeps full validation
of required fields against active defs.

## 2. Sensitive data PATCH (F8)
Core: add
```rust
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SensitivePatch {
    #[serde(default, deserialize_with = "double_option")] pub tin: Option<Option<String>>,
    #[serde(default, deserialize_with = "double_option")] pub tin_type: Option<Option<TinType>>,
    #[serde(default, deserialize_with = "double_option")] pub date_of_birth: Option<Option<NaiveDate>>,
    #[serde(default, deserialize_with = "double_option")] pub bank_routing: Option<Option<String>>,
    #[serde(default, deserialize_with = "double_option")] pub bank_account: Option<Option<String>>,
}
impl SensitivePatch { pub fn apply(&self, current: SensitiveData) -> SensitiveData }
```
After applying, `validate_sensitive` must also require: `tin` and `tin_type` both set or both null
(error on `tin_type`: `"set together with tin"`); `bank_routing` and `bank_account` both set or both null.
Store: `set_sensitive` takes `SensitivePatch`, loads current values, applies, validates, writes. Same audit
masking as today.
API: `PATCH /workers/{id}/sensitive` and `PUT /workers/{id}/sensitive` both route to this merge handler
(PUT kept so the current web UI works). An unknown key (e.g. `ssn`) → 422.

## 3. Departments (F9)
- `UpdateDepartment.code` and `.parent_id` get `#[serde(default, deserialize_with = "hrms_core::serde_util::double_option")]`,
  so `null` clears.
- Create or update to `active=true` under an **inactive** parent → Validation on `parent_id`: `"parent is inactive"`.
- Deactivating a department that has active children → Validation on `active`: `"has active sub-departments"`.

## 4. Active and matching references (F10)
`check_refs` gains `worker_id: Option<Uuid>` (the worker being changed; `None` on create) and checks, adding one
`FieldError` per problem:
- legal employer, home location, department exist **and are active** (`"is inactive"` when not);
- the home location's `legal_employer_id` equals the worker's legal employer (`home_location_id`:
  `"belongs to another legal employer"`);
- the manager exists, is not `terminated` (`manager_id`: `"is terminated"`), and following `manager_id` upward
  from the new manager (max 100 steps) never reaches `worker_id` (`manager_id`: `"would create a reporting cycle"`).
`create_work_location` / `update_work_location` (`organization.rs`): the legal employer must be active.

## Tests (minimum)
Core: `merge_values` (null removes, others replace, untouched keys kept); `validate_patch` (inactive same value ok,
inactive changed value fails, required-null fails, required-missing ok); `SensitivePatch::apply` + pairing rules.
Store/API:
- PATCH with one custom field keeps the others; GET-then-PATCH round trip after deactivating a field → 200.
- `PATCH /workers/{id}/sensitive {"bank_account":"..","bank_routing":".."}` keeps TIN and DOB;
  `{"ssn":"123"}` → 422; `{"tin_type":"ssn"}` alone on a worker with no TIN → 422.
- department `parent_id: null` clears; `code: null` clears; active child under inactive parent → 422;
  deactivating a parent with active child → 422.
- transfer to an inactive location → 422; legal employer change leaving a location of another employer → 422;
  manager cycle A→B→A → 422; terminated manager → 422; location under an inactive employer → 422.

## Done when
`cargo test --workspace && cargo clippy --workspace -- -D warnings` pass.
