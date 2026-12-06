# WP-212: Policies and acknowledgements (§6.14)

Read `../v0.2-design.md` first. Tables `policies`, `policy_versions`, `policy_acknowledgements` (migration 0019).
Uses WP-204 (`record_signature_in_tx`) and the body renderer from WP-209 (`templates::render_html` with an empty
context); both are merged before this WP starts.

## Files you own
- `crates/core/src/policies.rs`, `crates/store/src/policies.rs`, `crates/api/src/routes/policies.rs`

## Model
- A policy has a draft body you edit freely. `publish` copies title+body into `policy_versions` with
  `version = version + 1`, sets status `published`. Workers acknowledge a **version**; publishing a new version
  means they must acknowledge again.
- `worker_types`: JSON array, subset of `["employee","contractor"]`, at least one.
- `requires_signature`: the acknowledgement records an e-signature (typed name must equal the worker's legal name
  "first last"); otherwise a plain acknowledgement (checkbox).
- `required_at_onboarding`: WP-211 adds an acknowledgement task for it to new checklists.
```rust
#[serde(deny_unknown_fields)] pub struct NewPolicy { title, body, worker_types: Vec<WorkerType>,
    #[serde(default)] required_at_onboarding: bool, #[serde(default)] requires_signature: bool }
#[serde(deny_unknown_fields)] pub struct UpdatePolicy { title: Option<String>, body: Option<String>,
    worker_types: Option<Vec<WorkerType>>, required_at_onboarding: Option<bool>, requires_signature: Option<bool> }
pub struct Policy { id, organization_id, title, body, version: i32, status, worker_types, required_at_onboarding,
    requires_signature, published_at, created_by, created_at, updated_at }
#[serde(deny_unknown_fields)] pub struct AcknowledgeInput { pub version: i32, pub typed_name: Option<String>, #[serde(default)] pub consent: bool }
pub struct MyPolicy { pub policy_id, pub title, pub version, pub html: String, pub requires_signature: bool,
    pub acknowledged_at: Option<DateTime<Utc>> }
```
title 1..=200, body 1..=100_000.

## Store
- `PoliciesManage`: create, update (draft fields; allowed in any status), publish, archive, list, get,
  `acknowledgement_status(policy_id)` → per applicable worker (status candidate/active/inactive, type in
  worker_types): name, acknowledged_at for the current version or null.
- Publish notifies every applicable worker that has an active user (`notify`, kind "policy", link "/me/policies").
- Self (human): `my_policies(actor)`: published policies applicable to the actor's worker, current version, html via
  `templates::render_html(body, &Default::default())`. `acknowledge(actor, policy_id, input, client: (ip, user_agent))`:
  version must equal the current version (Conflict otherwise); if `requires_signature`, call
  `signatures::record_signature_in_tx` (subject_type "policy", document = version body bytes, title = policy title);
  insert the acknowledgement (already acknowledged → Conflict); then
  `UPDATE onboarding_tasks SET status='done', completed_by=?, completed_at=? WHERE worker_id=? AND policy_id=? AND status='open'`.
  Audit everything.

## API
`GET/POST /policies` · `GET/PATCH /policies/{id}` · `POST /policies/{id}/publish` · `POST /policies/{id}/archive` ·
`GET /policies/{id}/acknowledgements` · `GET /me/policies` · `POST /policies/{id}/acknowledge` (uses
`crate::client_info::ClientInfo`).

## Tests (minimum)
Publish → v1; employee sees it in my_policies; acknowledge v1 ok; again → 409; publish v2 → status shows
not acknowledged; acknowledge with wrong version → 409; requires_signature with wrong typed name → 422 and
right name creates a signature; contractor doesn't see an employee-only policy; an open onboarding task with that
policy_id becomes done (insert the checklist + task rows directly with SQL in the test); agent can't acknowledge
(403: humans only).

## Done when
`cargo test --workspace && cargo clippy --workspace -- -D warnings` pass.
