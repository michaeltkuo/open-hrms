# WP-209: Templates and the merge renderer

Read `../v0.2-design.md` first. PRD OFR-1. Table `templates` (migration 0016).

## Files you own
- `crates/core/src/templates.rs`, `crates/store/src/templates.rs`, `crates/api/src/routes/templates.rs`

## Body format (core, pure, no new crates)
A template body is plain text with a small Markdown subset plus merge fields:
- Blank line separates blocks. `# `, `## ` → `<h1>`, `<h2>`. Lines starting `- ` → `<ul><li>`. Other blocks → `<p>`,
  single newlines inside → `<br>`. `**x**` → `<strong>x</strong>`. Everything else is HTML-escaped
  (use `hrms_core::signatures::html_escape` if present; otherwise write your own private `escape`).
- Merge field: `{{ name }}` (spaces optional), `name` from `MERGE_FIELDS`. Values are escaped text, except the
  two `*_html` fields, which are inserted as given (they are built by our code).
```rust
pub const MERGE_FIELDS: &[&str] = &["organization.name", "legal_employer.name", "legal_employer.address",
  "candidate.first_name", "candidate.last_name", "candidate.full_name", "candidate.email",
  "offer.worker_type", "offer.start_date", "offer.expires_on", "offer.roles", "offer.location",
  "offer.department", "offer.manager", "offer.pay_terms_html", "offer.custom_clauses_html", "today"];
pub type MergeContext = BTreeMap<String, String>;
/// Unknown merge fields → Validation on `body` listing each unknown name.
pub fn validate_body(body: &str) -> Result<()>
/// Renders to an HTML fragment. A field missing from `ctx` renders as an empty string.
pub fn render_html(body: &str, ctx: &MergeContext) -> String
/// A full standalone HTML page (UTF-8, simple print CSS, `<title>`), wrapping a fragment. Used for letters.
pub fn html_page(title: &str, fragment: &str) -> String
pub fn sample_context() -> MergeContext   // realistic values for previews
pub fn default_templates() -> Vec<NewTemplate>  // one offer_letter (W-2), one contractor_agreement (1099), plain and neutral
```
The contractor template must not use employee language (no "employment", "employee", "hire"); a test checks it.

## Types and storage
```rust
pub enum TemplateKind { OfferLetter, ContractorAgreement }
#[serde(deny_unknown_fields)] pub struct NewTemplate { pub kind: TemplateKind, pub name: String, pub body: String }
#[serde(deny_unknown_fields)] pub struct UpdateTemplate { pub name: Option<String>, pub body: Option<String>, pub active: Option<bool> }
pub struct Template { id, organization_id, kind, name, body, active, created_at, updated_at }
```
name 1..=100 (unique per org+kind, case-insensitive → Conflict), body 1..=50_000.
Store fns (permission `TemplatesManage` for writes, `OffersRead` for reads): create, get, list(kind?, active?),
update, `install_defaults(store, actor) -> Vec<Template>` (inserts `default_templates()` that don't exist by name).
Offers (WP-210) copy the rendered HTML at send time, so editing a template never changes a sent offer.

## API
`GET/POST /templates` · `GET/PATCH /templates/{id}` · `POST /templates/defaults` (201, list) ·
`POST /templates/preview {"body"}` → `{"html": page}` using `sample_context()` (OffersRead).

## Tests (minimum)
Core: escaping (`<b>` in a value and in body text), headings/lists/paragraphs/bold, unknown field error, spaces in
`{{  today }}`, html fields not escaped, defaults validate, contractor wording test. Store: CRUD, duplicate name
Conflict, install_defaults twice creates 2 then 0. API: each route.

## Done when
`cargo test --workspace && cargo clippy --workspace -- -D warnings` pass.
