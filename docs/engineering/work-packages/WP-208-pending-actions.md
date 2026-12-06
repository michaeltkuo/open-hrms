# WP-208: Pending agent actions (PLT-8)

Read `../v0.2-design.md` (section "Pending agent actions") first. Table `pending_actions` (migration 0015).

## Files you own
- `crates/core/src/pending.rs`, `crates/store/src/pending.rs`, `crates/api/src/routes/pending.rs`
- `crates/api/src/pending_registry.rs` (scaffold stub; you add the first entry)
- `crates/api/src/routes/personnel_actions.rs`: only the `approve_action` handler + a test

## Core
```rust
pub enum PendingStatus { Pending, Approved, Rejected, Failed }
pub struct PendingAction { id, organization_id, kind: String, summary: String, payload: serde_json::Value,
    status, requested_by: Uuid, decided_by: Option<Uuid>, decided_at, decision_note: Option<String>,
    result: Option<serde_json::Value>, created_at, updated_at }
```

## Store
```rust
/// Any authenticated actor (normally an agent). Notifies users holding `notify_permission` (via
/// `notifications::notify_permission_holders`), kind "pending_action", link "/pending-actions".
pub async fn create_pending(store, actor, kind: &str, summary: &str, payload: Value, notify_permission: Permission) -> Result<PendingAction>
pub async fn list_pending(store, actor, status: Option<PendingStatus>) -> Result<Vec<PendingAction>>  // any human with OrgRead
pub async fn get_pending(store, actor, id) -> Result<PendingAction>
/// Marks the outcome after the API ran the executor. Human only (Forbidden for agents). Status must be pending (else Conflict).
pub async fn decide(store, actor, id, outcome: Decision) -> Result<PendingAction>
pub enum Decision { Approved { result: Value }, Rejected { note: String }, Failed { error: String } }
```
Audit every create/decide. Requesting user is `actor.user_id`.

## API
- `pending_registry.rs`:
  ```rust
  pub type Executor = fn(AppState, Actor, Value) -> futures::future::BoxFuture<'static, ApiResult<Value>>;
  pub fn executor(kind: &str) -> Option<Executor>
  ```
  (If `futures` isn't a dependency of hrms-api, use `Pin<Box<dyn Future<Output = ApiResult<Value>> + Send>>`.)
  Add kind `"personnel_action.approve"`: payload `{"id": uuid, "decision_note": string|null}`; runs
  `hrms_store::personnel_actions::approve_action` as the approving human and returns the action JSON.
- Routes: `GET /pending-actions?status=pending` · `GET /pending-actions/{id}` ·
  `POST /pending-actions/{id}/approve` (human only; looks up the executor; unknown kind → `decide(Failed)` and 422;
  executor error → `decide(Failed{error})` and returns that error's status; success → `decide(Approved)` 200) ·
  `POST /pending-actions/{id}/reject {"note"}` (note required).
- `approve_action` handler in `personnel_actions.rs`: if `actor.actor_type == ActorType::Agent`, call
  `create_pending(kind "personnel_action.approve", summary "Approve <action type> for <worker name> effective <date>",
  notify_permission PersonnelActionsApprove)` and return **202** with the pending action. Humans unchanged.

## Tests (minimum)
Agent approves a personnel action → 202, action still pending, an HR admin got a notification; human approves the
pending action → personnel action approved and pending action `approved`; agent can't approve the pending action
(403); reject needs a note; second approve → 409; executor failure (personnel action already cancelled) → pending
action `failed`.

## Done when
`cargo test --workspace && cargo clippy --workspace -- -D warnings` pass.
