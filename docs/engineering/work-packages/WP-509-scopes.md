# WP-509: Scoped permissions for managers (PLT-2)

Runs **last**, after every other v0.3–v0.5 Rust WP is merged; you may edit the store modules listed below. Migration **0040**.
Trial finding F16: "Managers can request actions for any worker."

## Rule
A user is **scoped** when they hold the `Manager` role and none of Owner, HrAdmin, PayrollAdmin, Accountant. A scoped
user's org-wide permissions apply only to workers **in scope**:
- workers who report to them, directly or indirectly (`workers.manager_id` chain from the user's own `worker_id`), plus
- workers matched by any rows in `user_scopes` for that user: `kind` in (`department`, `work_location`,
  `legal_employer`) with `ref_id`.
A scoped user with no linked worker and no `user_scopes` rows has an empty scope. Unscoped users are unchanged.
Self-service (`is_self`) is unchanged.

## Files you own
- `crates/core/src/scopes.rs`: `ScopeKind`, `UserScope`, `pub fn is_scoped(roles: &[AccessRole]) -> bool` (+ tests).
- `crates/store/src/scopes.rs`, `crates/api/src/routes/scopes.rs`, `crates/store/migrations/0040_user_scopes.sql`
  (`user_scopes(id, organization_id, user_id FK users, kind CHECK, ref_id BLOB, created_at)`, unique (user_id, kind, ref_id)).
- Edits to existing store modules, only to add the scope check described below.

## Store
```rust
/// None = unrestricted. Some(set) = the worker ids this actor may act on.
pub async fn worker_scope(tx: &mut SqliteConnection, actor: &Actor) -> Result<Option<HashSet<Uuid>>>
pub async fn require_in_scope(tx, actor, worker_id) -> Result<()>   // Forbidden "worker is outside your scope"
```
Manager chain: a recursive CTE over `workers.manager_id` starting at the actor's worker id (depth cap 20).
CRUD for `user_scopes` needs `UsersManage` (human only).

## Wiring (add `require_in_scope` / filter lists with `worker_scope`)
- `workers`: list and get.
- `personnel_actions`: request, list, approve/reject.
- `scheduling`: assign; list shifts filters to in-scope assignees plus open shifts.
- `time_entries`: list, create for others, edit; `timesheets`: list, approve, reject.
- `time_off_requests`: list, approve, deny.
- `feedback`, `training` (records, assignments), `offboarding`: reads and writes.
Grep each module for `actor.require(` and add the check right after it where a worker id is involved.

## API
`GET /users/{id}/scopes` · `POST /users/{id}/scopes {"kind","ref_id"}` · `DELETE /user-scopes/{id}`.

## Tests
(in `crates/store/tests/scopes.rs`) a manager sees only their reports (direct and indirect), a department scope adds
that department, an HrAdmin+Manager user is unrestricted, a scoped manager gets 403 requesting an action for an
outside worker, approving an outside timesheet, and approving an outside time-off request.

## Done when
`cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings` pass.
