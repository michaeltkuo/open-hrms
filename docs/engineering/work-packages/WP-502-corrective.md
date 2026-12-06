# WP-502: Corrective actions and performance improvement plans (FBK-6)

Read `../v0.3-v0.5-design.md` first. Migration **0035**. Uses signatures (WP-204) for acknowledgement.

## Files you own
- `crates/core/src/corrective.rs`, `crates/store/src/corrective.rs`, `crates/api/src/routes/corrective.rs`,
  `crates/store/migrations/0035_corrective.sql`

## Model
```rust
pub enum CorrectiveLevel { VerbalWarning, WrittenWarning, FinalWarning, Pip }
pub enum CorrectiveStatus { Draft, Issued, Acknowledged, Closed }
pub enum PipOutcome { Successful, Extended, Unsuccessful }
pub struct CorrectiveAction { id, organization_id, worker_id, level, incident_date: NaiveDate, summary: String /* 1..=500 */,
    details: String /* ≤ 20000 */, expectations: String, consequences: String, pip_start: Option<NaiveDate>, pip_end: Option<NaiveDate>,
    status, issued_at, issued_by, acknowledged_at, signature_id: Option<Uuid>, worker_comment: Option<String>,
    outcome: Option<PipOutcome>, closed_at, created_by, created_at, updated_at }
```
Rules: employees only (422 for contractors); `Pip` needs pip_start < pip_end (≤ 180 days apart), others must not set
them; `issue` (draft → issued, notifies the worker's user, link "/me/corrective"); worker `acknowledge` with typed name
+ consent (signature subject "corrective_action", document = summary+details+expectations+consequences text) and an
optional comment ≤ 5000 — acknowledging means receipt, not agreement (say so in the response `note`); `close` with
outcome (PIP: required). Read: `FeedbackRead` with HR/Owner, or the issuing manager, or the worker once issued.
Write: `FeedbackWrite`. Human only for acknowledge. Emit `corrective_action.issued`.

## API
`GET/POST /workers/{id}/corrective-actions` · `GET/PATCH /corrective-actions/{id}` (draft only) ·
`POST /corrective-actions/{id}/issue|acknowledge|close` · `GET /me/corrective-actions`.

## Tests
contractor → 422; pip dates; draft invisible to worker; issue→acknowledge creates signature; acknowledge twice → 409;
close PIP without outcome → 422; agent acknowledge → 403.

## Done when
`cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings` pass.
