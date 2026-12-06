# WP-503: HR cases (CASE-1..3)

Read `../v0.3-v0.5-design.md` first. Migration **0036**. Uses documents (WP-206) for evidence (category `other`,
confidential=true).

## Files you own
- `crates/core/src/cases.rs`, `crates/store/src/cases.rs`, `crates/api/src/routes/cases.rs`,
  `crates/store/migrations/0036_cases.sql`

## Model
```rust
pub enum CaseType { Complaint, HarassmentDiscrimination, Investigation, Accommodation, WorkplaceInjury, Other }
pub enum CaseStatus { Open, Investigating, Resolved, Closed }
pub enum PartyRole { Reporter, Subject, Witness, Affected }
pub struct Case { id, organization_id, number: String /* "CASE-2026-0001", per org per year */, case_type, status,
    title, summary, intake_by: Uuid, intake_channel: String /* hr|manager|self|other */, opened_on: NaiveDate,
    assigned_user_ids: Vec<Uuid>, outcome: Option<String>, closed_on: Option<NaiveDate>, created_at, updated_at }
pub struct CaseParty { case_id, worker_id: Option<Uuid>, name: Option<String> /* non-worker */, role: PartyRole }
pub struct CaseEntry { id, case_id, author_user_id, kind: String /* note|interview|evidence|status_change|outcome */,
    body: String, document_id: Option<Uuid>, at }
```
## Access (CASE-3)
- Everything needs `CasesAccess` (human only). HrAdmin/Owner see all cases; an Investigator sees only cases where
  their user id is in `assigned_user_ids`.
- **A subject never sees the case**: if the actor's worker_id is a `Subject` party, return NotFound even with
  `CasesAccess`.
- Self-intake: any human worker can `POST /me/cases` (type, title, summary) → case with themselves as Reporter;
  notifies `CasesAccess` holders who are HrAdmin/Owner. They can list their own reported cases' status (no entries).
- Every read of a case or its entries is audited (action "view"). Entries are append-only.
Emit nothing (cases are confidential).

## API
`GET/POST /cases` · `GET/PATCH /cases/{id}` (status, assigned_user_ids, outcome; closing requires outcome) ·
`POST /cases/{id}/parties` · `GET/POST /cases/{id}/entries` · `POST /me/cases` · `GET /me/cases`.

## Tests
case numbers sequence per year; investigator unassigned → 404; subject who is HR → 404; self-intake notifies HR;
agent → 403; view audited; entries can't be edited (no route); close without outcome → 422.

## Done when
`cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings` pass.
