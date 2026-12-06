# WP-202: Notifications and email delivery

Read `../v0.2-design.md` first. PRD PLT-4. The scaffold already ships the tables (migration 0010),
the core types and `hrms_store::notifications::{notify, public_url, notify_permission_holders}`. Do not change
their signatures; other WPs call them.

## Files you own
- `crates/core/src/notifications.rs` (add types; keep existing ones)
- `crates/store/src/notifications.rs` (add fns below; keep `notify`, `public_url`, `notify_permission_holders`)
- `crates/api/src/routes/notifications.rs`
- `crates/server/src/main.rs`: the `serve` command only (start the mail loop)
- `crates/store/Cargo.toml` + root `Cargo.toml` `[workspace.dependencies]`: add `lettre`
  (`default-features = false, features = ["tokio1", "tokio1-rustls", "rustls-native-certs", "smtp-transport", "builder", "ring"]`).
  If those feature names don't build, pick the closest rustls-only set and say so in your report.

## In-app (any signed-in user, their own rows only: `user_id = actor.user_id`)
- `list_notifications(store, actor, unread_only: bool, page)` newest first.
- `mark_read(store, actor, id)` (NotFound for another user's id), `mark_all_read(store, actor) -> u64`.
- `unread_count(store, actor) -> i64`.
Routes: `GET /notifications?unread=true&limit=&offset=`, `GET /notifications/unread-count` → `{"count": n}`,
`POST /notifications/{id}/read`, `POST /notifications/read-all` → `{"updated": n}`.
No audit rows for reads/marking read.

## Email
`email_outbox` columns (see migration 0010): `status` `queued|sent|failed`, `attempts`, `last_error`, `sent_at`.
```rust
pub enum MailMode { Log, File(PathBuf), Smtp(String /* url */) }
impl MailMode { pub fn from_env() -> MailMode }  // HRMS_MAIL: unset or "log" → Log; "file:/path" → File; "smtp://..." or "smtps://..." → Smtp
pub async fn deliver_pending_emails(store: &Store, mode: &MailMode, from: &str) -> Result<usize>
```
- Takes up to 50 `queued` rows (oldest first); for each: Log → `tracing::info!(to, subject)` (never the body);
  File → writes `<dir>/<outbox id>.eml` (RFC 5322 text: From, To, Subject, Date, MIME text/plain UTF-8, body);
  Smtp → `lettre::AsyncSmtpTransport::<Tokio1Executor>::from_url(url)?.build()` and send.
- Success → `sent`, `sent_at`. Failure → `attempts += 1`, `last_error`; after 5 attempts `failed`.
- `from` = env `HRMS_MAIL_FROM`, default `Open HRMS <no-reply@localhost>`.
Server `serve`: spawn a task that calls `deliver_pending_emails` every 30 s; log errors, never exit.

## Admin view
`GET /email-outbox?status=failed` (permission `OrgWrite`): id, to, subject, status, attempts, last_error, created_at
(no body). `POST /email-outbox/{id}/retry` (OrgWrite): sets `queued`, attempts 0.

## Tests (minimum)
Store: notify→list→unread_count=1→mark_read→0; another user can't see or mark it; mark_all_read; File mode writes
an .eml containing the subject; a failing Smtp URL (`smtp://127.0.0.1:1`) increments attempts and ends `failed`
after 5 calls. API: one test per route incl. 404 on another user's notification.

## Done when
`cargo test --workspace && cargo clippy --workspace -- -D warnings` pass.
