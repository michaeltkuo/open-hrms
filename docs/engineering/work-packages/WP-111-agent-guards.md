# WP-111: Agent guards, user/worker links, init guard (also covers WP-116)

Findings F2, F3, F11 in `../findings/2026-12-v0.1-trial.md`. Read them first.

## Files you own
- `crates/core/src/auth.rs`
- `crates/store/src/users.rs`
- `crates/store/src/workers.rs`: **only** the private fn `sensitive_access`
- `crates/api/src/routes/auth.rs`
- `crates/server/src/main.rs`: **only** the `init` command
- `crates/store/src/testing.rs`: make `bootstrap` use a unique owner email per call
  (`format!("owner-{}@test.dev", new_id())`), because emails become unique across organizations
- Any existing test, anywhere, that breaks **only** because two organizations reuse one owner email:
  you may change that email string and nothing else

## Domain (`crates/core/src/auth.rs`)
1. Add to `impl Permission`:
   ```rust
   /// Permissions an AI agent token may never use, whatever its user's roles.
   pub fn human_only(self) -> bool {
       matches!(self, Permission::SensitiveRead | Permission::SensitiveWrite | Permission::UsersManage)
   }
   ```
2. `Actor::require(p)`: if `self.actor_type == ActorType::Agent && p.human_only()`, return
   `Err(Error::Forbidden(format!("{} is not available to agent tokens", p.as_str())))`.
   `Actor::has(p)` returns `false` in the same case.
3. Add `pub fn is_human(&self) -> bool { self.actor_type == ActorType::User }`.
4. Unit tests: an agent actor with role Owner fails `require(SensitiveRead)`, `require(UsersManage)`,
   passes `require(WorkersRead)`; a user actor with Owner passes all three.

## Store
- `sensitive_access` (`workers.rs`, used by `get_sensitive` / `set_sensitive`): the self-service path
  becomes `actor.is_self(id) && actor.is_human()`; otherwise fall through to `actor.require(p)`, which now
  refuses agents. So an agent token on self gets `Error::Forbidden`.
- `create_token` (`users.rs`): if `actor.actor_type == ActorType::Agent`, return `Error::Forbidden("agent tokens cannot create tokens")`
  before anything else.
- `create_user`:
  - Email: trim, lowercase before storing. If any user in **any** organization has the same lowercase email,
    return `Error::Conflict("email already in use")`.
  - `worker_id` when `Some`: must exist in the actor's organization (`SELECT 1 FROM workers WHERE id=? AND organization_id=?`),
    else `Error::Validation` on field `worker_id` with message `"does not exist"`. If another user already has that
    `worker_id`, return `Error::Conflict("worker already has a user")`.
  - Do these checks inside the write transaction (`store.begin()` is `BEGIN IMMEDIATE`, so they are race-safe).
- `init_organization`: apply the same email normalization and the any-org email conflict check.
- `login(store, email, password)`: compare on `lower(email)` (trim + lowercase input). Fetch **all** active users
  with that email (legacy databases can have duplicates) and return a token for the first whose password verifies.
  Keep the current error for no match.
- Add `pub async fn organization_count(store: &Store) -> Result<i64>` (`SELECT COUNT(*) FROM organizations`).

## Server (`crates/server/src/main.rs`, `init` only)
Before calling `init_organization`, open the store and, if `organization_count > 0`, print
`error: <data dir> already holds an organization; use a new --data-dir` to stderr and exit with code 1.

## API
No route changes. Errors already map Forbidden→403, Conflict→409.

## Tests (minimum)
Store (`users.rs` tests):
- agent token actor (create one with `create_token(..., ActorType::Agent)` then `authenticate`) cannot
  `create_token` (403), cannot `create_user` (403), cannot `get_sensitive` on any worker incl. self-linked.
- `create_user` with nonexistent `worker_id` → Validation on `worker_id`; second user for same worker → Conflict;
  same email different case → Conflict; same email in a second org (bootstrap twice on one store) → Conflict.
- `login` with mixed-case email works.
API (`routes/auth.rs` tests): `POST /tokens` with an agent token → 403; `POST /users` with an agent token → 403.
Also add one test in `crates/api/src/routes/auth.rs` that `GET /workers/{id}/sensitive` with an owner **agent**
token returns 403 (create a worker via `POST /workers` with the owner user token first).

## Done when
Gate passes: `cargo test --workspace && cargo clippy --workspace -- -D warnings`.
