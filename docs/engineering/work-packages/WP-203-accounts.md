# WP-203: Accounts: invites, password reset, session expiry, login rate limit, logout

Read `../v0.2-design.md` first. PRD PLT-7. Tables come from migration 0009 (scaffold): `link_tokens`,
`login_failures`, and `api_tokens.expires_at`.

## Files you own
- `crates/core/src/accounts.rs`
- `crates/store/src/accounts.rs`
- `crates/store/src/users.rs`: only `authenticate`, `login`, and `create_token` (expiry argument)
- `crates/api/src/routes/accounts.rs`
- `crates/api/src/routes/auth.rs`: only the `login` and `create_token` handlers and their tests

## Rules
- Passwords: 10..=256 chars, not all whitespace (core `validate_password`).
- Link tokens: `hrms_core::accounts::new_link_token() -> (String /*plain hex, 64 chars*/, String /*sha256 hex*/)`.
  Purposes: `invite` (valid 7 days), `password_reset` (valid 1 hour). Single use (`used_at`). Creating a new
  link for the same user+purpose marks older unused ones used.
- Sessions: `login` creates a `user` token with `expires_at = now + 30 days`. `authenticate` rejects expired or
  revoked tokens (Unauthorized) and updates `last_used_at` at most once per minute. API/agent tokens made
  with `POST /tokens` take optional `expires_in_days` (1..=365); absent = never.
- Rate limit: each failed login inserts a `login_failures` row (lowercased email, ip, at). If an email has ≥ 5
  failures in the last 15 minutes, or an ip has ≥ 20, `login` returns `Error::TooManyRequests` (HTTP 429)
  **without checking the password**. A success deletes that email's failures.
- `login` gets an `ip: &str` argument; the handler passes `ClientInfo.ip` (extractor in `crates/api/src/extract.rs`).

## Store fns (`accounts.rs`)
```rust
/// Creates (or reuses) the user for a worker and emails an invite. Needs UsersManage (human only).
/// Role: Employee for employees, Contractor for contractors. Email: the worker's email (Validation on `email` if none).
pub async fn invite_worker(store: &Store, actor: &Actor, worker_id: Uuid) -> Result<Invite>
/// Same, for an existing user (no worker needed).
pub async fn invite_user(store: &Store, actor: &Actor, user_id: Uuid) -> Result<Invite>
/// For other modules (offers): creates the user if missing and the invite link inside `tx`, queues the email.
pub async fn create_invite_in_tx(tx: &mut Tx, actor: &Actor, worker_id: Uuid) -> Result<Invite>
pub async fn get_invite(store: &Store, token: &str) -> Result<InviteView>   // email, display_name, organization name; NotFound if bad/used/expired
pub async fn accept_invite(store: &Store, token: &str, password: &str) -> Result<String /*session token*/>
pub async fn request_password_reset(store: &Store, email: &str) -> Result<()>  // always Ok; emails only if an active user exists
pub async fn reset_password(store: &Store, token: &str, password: &str) -> Result<String /*session token*/> // also revokes all other user tokens
pub async fn logout(store: &Store, actor: &Actor, token: &str) -> Result<()>  // revokes this token
```
`Invite { user_id, email, expires_at }` (never return the plain token from an API; it goes only into the email).
Emails via `notify` with `email_to`; link `{public_url}/invite/{token}` or `/reset/{token}`. Audit: invite,
accept_invite, reset_password, logout (no secrets in audit).
For tests, add `#[cfg(test)] pub async fn last_link_token_for(...)`? No: tests read the plain token from the
queued email body in `email_outbox` (parse the link).

## Routes (`routes/accounts.rs`)
`POST /workers/{id}/invite` · `POST /users/{id}/invite` · `GET /public/invites/{token}` ·
`POST /public/invites/{token}/accept {"password"}` → `{"token"}` · `POST /auth/forgot {"email"}` → 202 ·
`POST /public/password-resets/{token} {"password"}` → `{"token"}` · `POST /auth/logout` → 204.

## Tests (minimum)
Invite → accept → login works; reused/expired invite → 404; agent can't invite (403); reset flow revokes old
tokens; forgot for unknown email → 202 and no outbox row; 5 bad passwords → 6th attempt with the right password
→ 429; expired session token → 401; logout → token 401 afterwards; `POST /tokens` with `expires_in_days: 0` → 422.

## Done when
`cargo test --workspace && cargo clippy --workspace -- -D warnings` pass.
