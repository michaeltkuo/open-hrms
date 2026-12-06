# WP-207: Bulk worker import from CSV (PPL-7)

Read `../v0.2-design.md` first. Table `import_profiles` (migration 0014). New crate allowed: `csv` (add to root
`[workspace.dependencies]` and `crates/core/Cargo.toml`).

## Files you own
- `crates/core/src/imports.rs`, `crates/store/src/imports.rs`, `crates/api/src/routes/imports.rs`
- `Cargo.toml` (workspace deps: add `csv = "1"`), `crates/core/Cargo.toml`

## Core (pure: parsing and mapping, no DB)
```rust
/// Our importable fields. Keys used in mappings.
pub const FIELDS: &[&str] = &["legal_first_name", "legal_middle_name", "legal_last_name", "preferred_name", "email",
  "phone", "address_line1", "address_line2", "city", "state", "postal_code", "worker_type", "flsa_status",
  "business_name", "start_date", "location_name", "department_name", "tin", "date_of_birth"];
pub struct Profile { pub name: String, pub mapping: BTreeMap<String /*field*/, String /*CSV header*/>, pub date_format: String }
/// Built-in profiles: "open_hrms" (header == field name) and "patriot_employees" (see below).
pub fn builtin_profiles() -> Vec<Profile>
pub struct ParsedRow { pub row: usize /*1-based data row*/, pub values: BTreeMap<String, String> }
/// Parses CSV text (header row required, BOM stripped, max 5000 data rows) and maps headers to fields.
/// Error lists headers the mapping expects but the file lacks (only legal_first_name and legal_last_name are mandatory).
pub fn parse(csv_text: &str, profile: &Profile) -> Result<Vec<ParsedRow>>
/// Turns one row into inputs: trims; "" → None; worker_type values: employee|w2|w-2 → employee, contractor|1099 → contractor
/// (case-insensitive; default from `default_type`); flsa: exempt|non_exempt|"non-exempt"|"nonexempt"; dates via `date_format`;
/// SSN accepts "123-45-6789" or 9 digits. Returns field errors as `(field, message)`.
pub fn row_to_input(row: &ParsedRow, profile: &Profile, default_type: WorkerType) -> std::result::Result<RowInput, Vec<(String, String)>>
pub struct RowInput { /* every FIELDS value typed: names String, Option<String>, worker_type WorkerType, flsa Option<FlsaStatus>,
    start_date Option<NaiveDate>, date_of_birth Option<NaiveDate>, tin Option<String> (digits only) */ }
```
`patriot_employees` profile (best guess at Patriot Software's employee export; mark it so in a doc comment and in the
API response `note`): First Name→legal_first_name, Middle Name→legal_middle_name, Last Name→legal_last_name,
Email→email, Phone→phone, Address 1→address_line1, Address 2→address_line2, City→city, State→state,
Zip→postal_code, Hire Date→start_date, SSN→tin, Birth Date→date_of_birth, Employee Type→worker_type,
date_format `%m/%d/%Y`.

## Store
```rust
#[serde(deny_unknown_fields)]
pub struct ImportRequest { pub profile: String /*builtin name or saved profile id*/, pub csv: String,
    pub legal_employer_id: Uuid, pub default_worker_type: WorkerType, #[serde(default)] pub dry_run: bool,
    /// Rows with a start date on or before today become active through an applied `hire` action (reason "import").
    #[serde(default)] pub hire_started: bool, #[serde(default)] pub allow_duplicates: bool }
pub struct RowResult { pub row: usize, pub status: RowStatus /* created | would_create | duplicate | error */,
    pub worker_id: Option<Uuid>, pub name: String, pub errors: Vec<FieldError> }
pub struct ImportReport { pub dry_run: bool, pub created: usize, pub errors: usize, pub duplicates: usize, pub rows: Vec<RowResult>, pub note: Option<String> }
pub async fn import_workers(store, actor, req: ImportRequest) -> Result<ImportReport>
pub async fn save_profile / list_profiles / get_profile  // CRUD for custom profiles (mapping keys must be in FIELDS)
```
Rules: permission `ImportsRun` **and** `WorkersWrite`; if any row has `tin` or `date_of_birth`, also `SensitiveWrite`
(so agents can't import those). `location_name` / `department_name` resolve by case-insensitive name in the org
(unknown → row error). Duplicate = an existing worker or an earlier row with the same lowercase email, or the same
first+last name when there's no email. Each row runs in its own transaction via the existing services
(`workers::create_worker`, `workers::set_sensitive` with a full patch, and for `hire_started`
`personnel_actions::insert_action_in_tx` (scaffold) with type `hire`, status `applied`, then
`workers::apply_employment_change` to `active` with the start date). One failing row never stops the others.
Dry run validates everything (including duplicate checks) and writes nothing.

## API
`POST /imports/workers` → ImportReport (200) · `GET /import-profiles` (builtin + saved) · `POST /import-profiles` (201) ·
`GET /import-profiles/{id}`. Body limit 5 MB on `POST /imports/workers`.

## Tests (minimum)
Core: parse with BOM; missing mandatory header; Patriot dates `03/04/2025`; SSN formats; worker_type synonyms.
Store: dry run writes nothing; real run creates candidates; `hire_started` makes active with an applied hire action;
duplicate email skipped; bad state on one row doesn't stop others; agent with tin column → 403; unknown department →
row error. API: one import call and profile CRUD.

## Done when
`cargo test --workspace && cargo clippy --workspace -- -D warnings` pass.
