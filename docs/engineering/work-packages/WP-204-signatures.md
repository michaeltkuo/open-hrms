# WP-204: E-signature records

Read `../v0.2-design.md` first. PRD OFR-5. Table `signatures` from migration 0011 (scaffold).
Used later by offers (WP-210) and policies (WP-212); they call `record_signature_in_tx`.

## Files you own
- `crates/core/src/signatures.rs`, `crates/store/src/signatures.rs`, `crates/api/src/routes/signatures.rs`

## Core
```rust
/// What the signer sends.
#[serde(deny_unknown_fields)]
pub struct SignInput { pub typed_name: String, pub consent: bool }
/// Fixed consent wording shown next to the box; stored with every signature.
pub const CONSENT_TEXT: &str = "I agree to sign this document electronically. My typed name is my signature and has the same effect as a handwritten signature.";
pub struct Signature { id, organization_id, subject_type: String, subject_id: Uuid, signer_user_id: Option<Uuid>,
    signer_name: String /*expected legal name*/, signer_email: Option<String>, typed_name: String, consent_text: String,
    ip: String, user_agent: String, document_title: String, document_sha256: String, signed_at: DateTime<Utc>, created_at }
/// consent must be true ("consent": "must be accepted"); typed_name 2..=200 chars, and equal to `expected_name`
/// after trimming, collapsing inner whitespace and lowercasing ("typed_name": "must match <expected_name>").
pub fn validate_sign(input: &SignInput, expected_name: &str) -> Result<()>
pub fn sha256_hex(bytes: &[u8]) -> String
/// An HTML fragment (escaped) for a certificate page: document title, sha256, signer, typed name, email,
/// signed at (UTC, RFC 3339), IP, user agent, consent text, signature id.
pub fn certificate_html(sig: &Signature) -> String
pub fn html_escape(s: &str) -> String   // & < > " '
```
Use `sha2` (already a workspace dependency) for hashing.

## Store
```rust
pub struct SignatureRecord { pub organization_id: Uuid, pub subject_type: &'static str, pub subject_id: Uuid,
    pub signer_user_id: Option<Uuid>, pub signer_name: String, pub signer_email: Option<String>,
    pub input: SignInput, pub ip: String, pub user_agent: String, pub document_title: String, pub document: Vec<u8> }
/// Validates, hashes the document, inserts, audits as `actor` (action "sign"). No permission check: callers decide.
pub async fn record_signature_in_tx(tx: &mut Tx, actor: &Actor, rec: SignatureRecord) -> Result<Signature>
/// DocumentsRead, or the signer themself (signer_user_id == actor.user_id).
pub async fn get_signature(store: &Store, actor: &Actor, id: Uuid) -> Result<Signature>
/// sha256 of `document` equals the stored hash.
pub fn verify(sig: &Signature, document: &[u8]) -> bool
```
Audit stores the record without the document bytes.

## API
`GET /signatures/{id}` → Signature JSON. `GET /signatures/{id}/certificate` → `text/html` page wrapping
`certificate_html`. `ip`/`user_agent` come from `crate::client_info::ClientInfo` (scaffold) in the routes that sign
(WP-210, WP-212), not here.

## Tests (minimum)
Core: name matching (case, extra spaces ok; different name fails), consent false fails, sha256 of "abc" is
`ba7816bf…15ad`, `certificate_html` escapes `<script>`. Store: record + get; another org → NotFound; signer can
read own; Employee without DocumentsRead who is not the signer → 403; `verify` true/false. API: both routes.

## Done when
`cargo test --workspace && cargo clippy --workspace -- -D warnings` pass.
