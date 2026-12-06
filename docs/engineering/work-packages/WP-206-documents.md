# WP-206: Document store with confidential files

Read `../v0.2-design.md` first. PRD DOC-1..8. Table `documents` (migration 0013). Files are stored encrypted
under `store.files_dir` (scaffold field on `Store`; tests get a temp dir).

## Files you own
- `crates/core/src/documents.rs`, `crates/store/src/documents.rs`, `crates/api/src/routes/documents.rs`

## Core
```rust
pub enum DocumentCategory { OfferLetter, ContractorAgreement, TaxForm, I9, Identity, CertificateOfInsurance,
    BusinessLicense, Policy, Medical, Certification, Other }      // snake_case, as_str/parse
impl DocumentCategory { /// I9, Identity, Medical are always confidential (DOC-8).
    pub fn always_confidential(self) -> bool }
pub struct Document { id, organization_id, worker_id: Option<Uuid>, category, title, filename, content_type,
    size_bytes: i64, sha256: String, confidential: bool, expires_on: Option<NaiveDate>, signature_id: Option<Uuid>,
    uploaded_by: Uuid, archived_at: Option<DateTime<Utc>>, created_at }
#[serde(deny_unknown_fields)]
pub struct NewDocument { pub worker_id: Option<Uuid>, pub category: DocumentCategory, pub title: String,
    pub filename: String, pub content_type: String, pub content_base64: String,
    pub expires_on: Option<NaiveDate>, #[serde(default)] pub confidential: bool }
pub const MAX_BYTES: usize = 10 * 1024 * 1024;
pub const ALLOWED_TYPES: &[&str] = &["application/pdf", "image/png", "image/jpeg", "image/heic", "text/html", "text/plain"];
pub fn validate_new_document(d: &NewDocument) -> Result<Vec<u8>>   // returns decoded bytes
```
Rules: title 1..=200; filename 1..=200, no `/`, `\` or control chars; content type in the list; base64 decodes
(use the `base64` workspace crate, standard engine) to 1..=MAX_BYTES bytes. Confidential = flag OR
`always_confidential`.

## Store
Bytes: `store.crypto.encrypt(&bytes)` written to `files_dir/<org id>/<doc id>.bin` (create dirs). Write the file
before the DB insert; if the insert fails, delete the file.
```rust
pub async fn upload_document(store, actor, input: NewDocument) -> Result<Document>
/// For other modules (signed offer letters, policy copies): bytes already in hand, inside the caller's tx.
/// `actor` is only used for `uploaded_by` and the audit row.
pub async fn store_document_in_tx(store: &Store, tx: &mut Tx, actor: &Actor, worker_id: Option<Uuid>,
    category: DocumentCategory, title: &str, filename: &str, content_type: &str, bytes: &[u8],
    signature_id: Option<Uuid>) -> Result<Document>
pub async fn list_documents(store, actor, worker_id: Option<Uuid>, category: Option<DocumentCategory>, include_archived: bool) -> Result<Vec<Document>>
pub async fn get_document(store, actor, id) -> Result<Document>
pub async fn read_content(store, actor, id) -> Result<(Document, Vec<u8>)>   // audits action "download"
pub async fn archive_document(store, actor, id) -> Result<Document>
pub async fn expiring_documents(store, actor, within_days: i64, today: NaiveDate) -> Result<Vec<Document>>
```
Access:
- Non-confidential: read `DocumentsRead`; write `DocumentsWrite`.
- Confidential: also `ConfidentialAccess` (human only), for read **and** list (lists silently skip confidential
  rows the actor can't see).
- Self (`actor.is_self(worker_id)` **and** `actor.is_human()`): may upload to their own `worker_id` in categories
  tax_form, i9, identity, certificate_of_insurance, business_license, certification, other; may list and read
  their own documents, confidential included. Self may not archive.
- Organization-level documents (`worker_id: None`) need the permissions; no self rule.
Audit: create/archive with metadata only; "download" with `{id, title}`.

## API
`POST /documents` (201) · `GET /documents?worker_id=&category=&include_archived=` · `GET /documents/{id}` ·
`GET /documents/{id}/content` (raw bytes; `Content-Type` stored type; `Content-Disposition: attachment; filename="…"`
with the filename's `"` removed; `X-Content-Type-Options: nosniff`) · `POST /documents/{id}/archive` ·
`GET /documents/expiring?within_days=30`. Request body limit for `POST /documents`: 15 MB (set with
`DefaultBodyLimit::max` on that route only).

## Tests (minimum)
Core: validation table (bad base64, too big, bad type, filename with `/`), I-9 always confidential.
Store: upload→read round-trip returns identical bytes; file on disk is not the plaintext; HR admin reads
confidential, PayrollAdmin lists without confidential rows and gets 403 on reading one; employee uploads own
i9 and reads it, can't read another worker's; agent token can't read confidential (403); other org 404; expiring
list. API: upload + content download headers.

## Done when
`cargo test --workspace && cargo clippy --workspace -- -D warnings` pass.
