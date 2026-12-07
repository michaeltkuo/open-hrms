# WP-508: Terminology and starter templates

Read `../v0.3-v0.5-design.md` first. Migration **0039**. Lets an organization rename UI terms (e.g. "Event" → "Wedding",
"Shift" → "Booking") and install starter setups (sector-neutral samples for a demo).

## Files you own
- `crates/core/src/terminology.rs`, `crates/store/src/terminology.rs`, `crates/api/src/routes/terminology.rs`,
  `crates/store/migrations/0039_terminology.sql`

## Model
```rust
/// Terms the UI may rename: key → default singular/plural.
pub const TERMS: &[(&str, &str, &str)] = &[("worker","Worker","Workers"),("employee","Employee","Employees"),
  ("contractor","Contractor","Contractors"),("event","Event","Events"),("shift","Shift","Shifts"),("job_role","Job role","Job roles"),
  ("department","Department","Departments"),("work_location","Work location","Work locations"),("legal_employer","Legal employer","Legal employers"),
  ("contracting_entity","Contracting entity","Contracting entities"),("manager","Manager","Managers"),("offer","Offer","Offers")];
pub struct Term { pub key: String, pub singular: String, pub plural: String, pub custom: bool }
pub struct StarterKit { pub key: &'static str, pub name: &'static str, pub description: &'static str,
    pub roles: Vec<(name, pay basis, default rate cents)>, pub departments: Vec<&'static str>, pub custom_fields: Vec<NewCustomFieldDef>, pub terms: Vec<(key, singular, plural)> }
pub fn starter_kits() -> Vec<StarterKit>   // "events_studio" (photography/video crews: Lead photographer per_event, Second shooter per_event, Editor per_unit "image", Coordinator hourly; terms event→Event), "retail_store" (Cashier hourly, Shift lead hourly, Store manager salary), "professional_office" (Associate salary, Coordinator hourly)
```
Table `org_terms(organization_id, key, singular, plural)`. Store: `get_terms(actor)` (any signed-in user; defaults
merged with overrides), `set_term(key, singular, plural)` / `reset_term(key)` (`OrgWrite`; 1..=40 chars; unknown key
→ 422). `install_starter_kit(key)` (`OrgWrite`): creates the roles, departments and custom fields through the existing
store fns (`roles::create_role`, `departments::create_department`, `custom_fields::create_custom_field`), skipping any
whose name/key already exists, and sets the terms; returns counts. Emit nothing.

## API
`GET /terms` · `PUT /terms/{key}` · `DELETE /terms/{key}` · `GET /starter-kits` · `POST /starter-kits/{key}/install`.

## Tests
defaults; override and reset; unknown key 422; install twice creates then skips; permissions.

## Done when
`cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings` pass.
