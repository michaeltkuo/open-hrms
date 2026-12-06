//! Notifications and the email outbox (v0.2; WP-202). `notify`, `notify_permission_holders` and `public_url`
//! are used by other modules: keep their signatures.
use std::path::PathBuf;

use chrono::{DateTime, Utc};
use hrms_core::auth::{AccessRole, Actor, Permission};
use hrms_core::ids::new_id;
use hrms_core::notifications::{EmailOutboxItem, EmailStatus, NewNotification, Notification, Page};
use hrms_core::{Error, Result};
use lettre::message::Mailbox;
use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};
use uuid::Uuid;

use crate::Store;
use crate::audit;
use crate::db::{Tx, db_err, now};

/// Send attempts before an outbox row is marked `failed`.
const MAX_ATTEMPTS: i64 = 5;
/// Queued emails handled per delivery pass.
const BATCH: i64 = 50;
/// Rows returned by the admin outbox listing.
const ADMIN_LIST_LIMIT: i64 = 500;

/// Base URL for links in emails: env `HRMS_PUBLIC_URL`, default `http://127.0.0.1:7400`. No trailing slash.
pub fn public_url() -> String {
    std::env::var("HRMS_PUBLIC_URL")
        .unwrap_or_else(|_| "http://127.0.0.1:7400".into())
        .trim_end_matches('/')
        .to_string()
}

/// Inserts an in-app notification (when `user_id` is set) and queues an email (when `email_to` is set),
/// inside the caller's transaction. The email body is the notification body plus the full link.
pub async fn notify(tx: &mut Tx, n: NewNotification) -> Result<()> {
    let t = now();
    if let Some(user_id) = n.user_id {
        sqlx::query(
            "INSERT INTO notifications (id, organization_id, user_id, kind, title, body, link, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(new_id())
        .bind(n.organization_id)
        .bind(user_id)
        .bind(&n.kind)
        .bind(&n.title)
        .bind(&n.body)
        .bind(&n.link)
        .bind(t)
        .execute(&mut **tx)
        .await
        .map_err(db_err)?;
    }
    if let Some(to) = &n.email_to {
        let mut body = n.body.clone();
        if let Some(link) = &n.link {
            let url = if link.starts_with("http") {
                link.clone()
            } else {
                format!("{}{}", public_url(), link)
            };
            body = format!("{body}\n\n{url}\n");
        }
        sqlx::query(
            "INSERT INTO email_outbox (id, organization_id, to_address, subject, body, status, created_at)
             VALUES (?, ?, ?, ?, ?, 'queued', ?)",
        )
        .bind(new_id())
        .bind(n.organization_id)
        .bind(to)
        .bind(&n.title)
        .bind(body)
        .bind(t)
        .execute(&mut **tx)
        .await
        .map_err(db_err)?;
    }
    Ok(())
}

/// In-app notification to every active user whose roles grant `permission` (no email).
pub async fn notify_permission_holders(
    tx: &mut Tx,
    organization_id: Uuid,
    permission: Permission,
    kind: &str,
    title: &str,
    body: &str,
    link: Option<&str>,
) -> Result<()> {
    let rows: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT u.id, r.role FROM users u JOIN user_roles r ON r.user_id = u.id
         WHERE u.organization_id = ? AND u.active = 1",
    )
    .bind(organization_id)
    .fetch_all(&mut **tx)
    .await
    .map_err(db_err)?;
    let granted = permission.granted_to();
    let mut users: Vec<Uuid> = rows
        .into_iter()
        .filter(|(_, role)| AccessRole::parse(role).is_some_and(|r| granted.contains(&r)))
        .map(|(id, _)| id)
        .collect();
    users.sort();
    users.dedup();
    for user_id in users {
        notify(
            tx,
            NewNotification {
                organization_id,
                user_id: Some(user_id),
                email_to: None,
                kind: kind.into(),
                title: title.into(),
                body: body.into(),
                link: link.map(Into::into),
            },
        )
        .await?;
    }
    Ok(())
}

// ---------- in-app notifications (own rows only; no audit) ----------

#[derive(sqlx::FromRow)]
struct NotificationRow {
    id: Uuid,
    organization_id: Uuid,
    user_id: Uuid,
    kind: String,
    title: String,
    body: String,
    link: Option<String>,
    read_at: Option<DateTime<Utc>>,
    created_at: DateTime<Utc>,
}

impl From<NotificationRow> for Notification {
    fn from(r: NotificationRow) -> Self {
        Notification {
            id: r.id,
            organization_id: r.organization_id,
            user_id: r.user_id,
            kind: r.kind,
            title: r.title,
            body: r.body,
            link: r.link,
            read_at: r.read_at,
            created_at: r.created_at,
        }
    }
}

/// The actor's own notifications, newest first. `unread_only` keeps only rows with no `read_at`.
pub async fn list_notifications(
    store: &Store,
    actor: &Actor,
    unread_only: bool,
    page: Page,
) -> Result<Vec<Notification>> {
    let page = Page::new(Some(page.limit), Some(page.offset));
    let rows = sqlx::query_as::<_, NotificationRow>(
        "SELECT id, organization_id, user_id, kind, title, body, link, read_at, created_at
         FROM notifications
         WHERE organization_id = ? AND user_id = ? AND (? = 0 OR read_at IS NULL)
         ORDER BY created_at DESC, id DESC
         LIMIT ? OFFSET ?",
    )
    .bind(actor.organization_id)
    .bind(actor.user_id)
    .bind(i64::from(unread_only))
    .bind(page.limit)
    .bind(page.offset)
    .fetch_all(&store.pool)
    .await
    .map_err(db_err)?;
    Ok(rows.into_iter().map(Into::into).collect())
}

/// Number of the actor's notifications with no `read_at`.
pub async fn unread_count(store: &Store, actor: &Actor) -> Result<i64> {
    sqlx::query_scalar(
        "SELECT COUNT(*) FROM notifications
         WHERE organization_id = ? AND user_id = ? AND read_at IS NULL",
    )
    .bind(actor.organization_id)
    .bind(actor.user_id)
    .fetch_one(&store.pool)
    .await
    .map_err(db_err)
}

async fn get_notification(store: &Store, actor: &Actor, id: Uuid) -> Result<Notification> {
    sqlx::query_as::<_, NotificationRow>(
        "SELECT id, organization_id, user_id, kind, title, body, link, read_at, created_at
         FROM notifications WHERE organization_id = ? AND user_id = ? AND id = ?",
    )
    .bind(actor.organization_id)
    .bind(actor.user_id)
    .bind(id)
    .fetch_optional(&store.pool)
    .await
    .map_err(db_err)?
    .map(Into::into)
    .ok_or(Error::NotFound("notification"))
}

/// Marks one of the actor's notifications read (keeps the first `read_at`). Another user's id is `NotFound`.
pub async fn mark_read(store: &Store, actor: &Actor, id: Uuid) -> Result<Notification> {
    let res = sqlx::query(
        "UPDATE notifications SET read_at = COALESCE(read_at, ?)
         WHERE organization_id = ? AND user_id = ? AND id = ?",
    )
    .bind(now())
    .bind(actor.organization_id)
    .bind(actor.user_id)
    .bind(id)
    .execute(&store.pool)
    .await
    .map_err(db_err)?;
    if res.rows_affected() == 0 {
        return Err(Error::NotFound("notification"));
    }
    get_notification(store, actor, id).await
}

/// Marks every unread notification of the actor read. Returns how many rows changed.
pub async fn mark_all_read(store: &Store, actor: &Actor) -> Result<u64> {
    let res = sqlx::query(
        "UPDATE notifications SET read_at = ?
         WHERE organization_id = ? AND user_id = ? AND read_at IS NULL",
    )
    .bind(now())
    .bind(actor.organization_id)
    .bind(actor.user_id)
    .execute(&store.pool)
    .await
    .map_err(db_err)?;
    Ok(res.rows_affected())
}

// ---------- email delivery ----------

/// Where the mail loop sends queued emails. Set with env `HRMS_MAIL`.
/// No `Debug` derive: the SMTP URL may contain a password and must not end up in logs.
#[derive(Clone)]
pub enum MailMode {
    /// Log the recipient and subject only (default).
    Log,
    /// Write one `<outbox id>.eml` per email into this directory.
    File(PathBuf),
    /// Send through this SMTP URL (`smtp://` or `smtps://`).
    Smtp(String),
}

impl MailMode {
    /// Reads env `HRMS_MAIL`: unset or `log` → Log; `file:/path` → File; `smtp://…` or `smtps://…` → Smtp.
    /// Anything else logs a warning and uses Log.
    pub fn from_env() -> MailMode {
        Self::parse(std::env::var("HRMS_MAIL").ok().as_deref())
    }

    fn parse(value: Option<&str>) -> MailMode {
        let v = value.map(str::trim).unwrap_or("");
        if v.is_empty() || v == "log" {
            return MailMode::Log;
        }
        if let Some(path) = v.strip_prefix("file:") {
            return MailMode::File(PathBuf::from(path));
        }
        if v.starts_with("smtp://") || v.starts_with("smtps://") {
            return MailMode::Smtp(v.to_string());
        }
        tracing::warn!("HRMS_MAIL is not recognized; emails will only be logged");
        MailMode::Log
    }
}

fn build_message(
    from: &str,
    to: &str,
    subject: &str,
    body: &str,
) -> std::result::Result<Message, String> {
    let from: Mailbox = from.parse().map_err(|e| format!("invalid sender: {e}"))?;
    let to: Mailbox = to.parse().map_err(|e| format!("invalid recipient: {e}"))?;
    Message::builder()
        .from(from)
        .to(to)
        .subject(subject)
        .body(body.to_string())
        .map_err(|e| e.to_string())
}

/// Sends one outbox email. Errors are returned as text for `last_error`.
async fn send_one(
    mode: &MailMode,
    from: &str,
    id: Uuid,
    to: &str,
    subject: &str,
    body: &str,
) -> std::result::Result<(), String> {
    match mode {
        MailMode::Log => {
            tracing::info!(to = %to, subject = %subject, "email (log mode)");
            Ok(())
        }
        MailMode::File(dir) => {
            let msg = build_message(from, to, subject, body)?;
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            std::fs::write(dir.join(format!("{id}.eml")), msg.formatted())
                .map_err(|e| e.to_string())
        }
        MailMode::Smtp(url) => {
            let msg = build_message(from, to, subject, body)?;
            let transport = AsyncSmtpTransport::<Tokio1Executor>::from_url(url)
                .map_err(|e| e.to_string())?
                .build();
            transport
                .send(msg)
                .await
                .map(|_| ())
                .map_err(|e| e.to_string())
        }
    }
}

/// Sends up to 50 queued outbox rows, oldest first. Success → `sent`; failure → `attempts + 1`
/// and `last_error`, and after 5 attempts the row becomes `failed`. Returns how many were sent.
/// Only the loop in `hrms serve` should call this.
pub async fn deliver_pending_emails(store: &Store, mode: &MailMode, from: &str) -> Result<usize> {
    let rows: Vec<(Uuid, String, String, String, i64)> = sqlx::query_as(
        "SELECT id, to_address, subject, body, attempts FROM email_outbox
         WHERE status = 'queued' ORDER BY created_at, id LIMIT ?",
    )
    .bind(BATCH)
    .fetch_all(&store.pool)
    .await
    .map_err(db_err)?;

    let mut sent = 0;
    for (id, to, subject, body, attempts) in rows {
        let attempts = attempts + 1;
        match send_one(mode, from, id, &to, &subject, &body).await {
            Ok(()) => {
                sqlx::query(
                    "UPDATE email_outbox SET status = 'sent', attempts = ?, last_error = NULL, sent_at = ?
                     WHERE id = ?",
                )
                .bind(attempts)
                .bind(now())
                .bind(id)
                .execute(&store.pool)
                .await
                .map_err(db_err)?;
                sent += 1;
            }
            Err(error) => {
                tracing::warn!(outbox_id = %id, attempts, "email delivery failed: {error}");
                let status = if attempts >= MAX_ATTEMPTS {
                    "failed"
                } else {
                    "queued"
                };
                sqlx::query(
                    "UPDATE email_outbox SET status = ?, attempts = ?, last_error = ? WHERE id = ?",
                )
                .bind(status)
                .bind(attempts)
                .bind(&error)
                .bind(id)
                .execute(&store.pool)
                .await
                .map_err(db_err)?;
            }
        }
    }
    Ok(sent)
}

// ---------- admin outbox view (OrgWrite) ----------

#[derive(sqlx::FromRow)]
struct EmailRow {
    id: Uuid,
    to_address: String,
    subject: String,
    status: String,
    attempts: i64,
    last_error: Option<String>,
    created_at: DateTime<Utc>,
}

impl TryFrom<EmailRow> for EmailOutboxItem {
    type Error = Error;
    fn try_from(r: EmailRow) -> Result<Self> {
        let status = EmailStatus::parse(&r.status)
            .ok_or_else(|| Error::internal(format!("unknown email status {}", r.status)))?;
        Ok(EmailOutboxItem {
            id: r.id,
            to: r.to_address,
            subject: r.subject,
            status,
            attempts: r.attempts,
            last_error: r.last_error,
            created_at: r.created_at,
        })
    }
}

const EMAIL_COLS: &str = "id, to_address, subject, status, attempts, last_error, created_at";

/// Outbox rows for the organization, newest first, optionally filtered by status. No bodies.
pub async fn list_email_outbox(
    store: &Store,
    actor: &Actor,
    status: Option<EmailStatus>,
) -> Result<Vec<EmailOutboxItem>> {
    actor.require(Permission::OrgWrite)?;
    let status = status.map(EmailStatus::as_str);
    let rows = sqlx::query_as::<_, EmailRow>(
        "SELECT id, to_address, subject, status, attempts, last_error, created_at
         FROM email_outbox
         WHERE organization_id = ? AND (? IS NULL OR status = ?)
         ORDER BY created_at DESC, id DESC
         LIMIT ?",
    )
    .bind(actor.organization_id)
    .bind(status)
    .bind(status)
    .bind(ADMIN_LIST_LIMIT)
    .fetch_all(&store.pool)
    .await
    .map_err(db_err)?;
    rows.into_iter().map(TryFrom::try_from).collect()
}

/// Requeues an outbox row: `status` `queued`, `attempts` 0, `last_error` cleared. A row already
/// `sent` is refused (Conflict) so that a retry can never send the same email twice.
pub async fn retry_email(store: &Store, actor: &Actor, id: Uuid) -> Result<EmailOutboxItem> {
    actor.require(Permission::OrgWrite)?;
    let mut tx = store.begin().await?;
    let before: EmailOutboxItem = sqlx::query_as::<_, EmailRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {EMAIL_COLS} FROM email_outbox WHERE organization_id = ? AND id = ?"
    )))
    .bind(actor.organization_id)
    .bind(id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_err)?
    .ok_or(Error::NotFound("email"))?
    .try_into()?;
    if before.status == EmailStatus::Sent {
        return Err(Error::Conflict("the email was already sent".into()));
    }
    sqlx::query(
        "UPDATE email_outbox SET status = 'queued', attempts = 0, last_error = NULL
         WHERE organization_id = ? AND id = ?",
    )
    .bind(actor.organization_id)
    .bind(id)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    let after = EmailOutboxItem {
        status: EmailStatus::Queued,
        attempts: 0,
        last_error: None,
        ..before.clone()
    };
    audit::record(
        &mut tx,
        actor,
        "retry",
        "email_outbox",
        id,
        Some(&before),
        Some(&after),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(after)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{actor_with, setup};

    #[tokio::test]
    async fn notify_writes_row_and_outbox() {
        let (store, owner) = setup().await;
        let mut tx = store.begin().await.unwrap();
        notify(
            &mut tx,
            NewNotification {
                organization_id: owner.organization_id,
                user_id: Some(owner.user_id),
                email_to: Some("a@example.com".into()),
                kind: "test".into(),
                title: "Hello".into(),
                body: "Body".into(),
                link: Some("/x".into()),
            },
        )
        .await
        .unwrap();
        notify_permission_holders(
            &mut tx,
            owner.organization_id,
            Permission::UsersManage,
            "test",
            "T",
            "B",
            None,
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM notifications")
            .fetch_one(&store.pool)
            .await
            .unwrap();
        assert_eq!(n, 2);
        let body: String = sqlx::query_scalar("SELECT body FROM email_outbox")
            .fetch_one(&store.pool)
            .await
            .unwrap();
        assert!(body.ends_with("http://127.0.0.1:7400/x\n"));
    }

    /// Writes one in-app notification for `user` and returns its id.
    async fn notify_user(store: &Store, org: Uuid, user: Uuid, title: &str) {
        let mut tx = store.begin().await.unwrap();
        notify(
            &mut tx,
            NewNotification {
                organization_id: org,
                user_id: Some(user),
                email_to: None,
                kind: "test".into(),
                title: title.into(),
                body: "Body".into(),
                link: None,
            },
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }

    async fn first_id(store: &Store, user: Uuid) -> Uuid {
        sqlx::query_scalar(
            "SELECT id FROM notifications WHERE user_id = ? ORDER BY created_at LIMIT 1",
        )
        .bind(user)
        .fetch_one(&store.pool)
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn notification_list_unread_and_mark_read() {
        let (store, owner) = setup().await;
        notify_user(&store, owner.organization_id, owner.user_id, "One").await;
        assert_eq!(unread_count(&store, &owner).await.unwrap(), 1);
        let id = first_id(&store, owner.user_id).await;

        let read = mark_read(&store, &owner, id).await.unwrap();
        assert!(read.read_at.is_some());
        assert_eq!(unread_count(&store, &owner).await.unwrap(), 0);

        // Marking again keeps the first read time and still succeeds.
        mark_read(&store, &owner, id).await.unwrap();
        assert_eq!(
            list_notifications(&store, &owner, true, Page::default())
                .await
                .unwrap()
                .len(),
            0
        );
        assert_eq!(
            list_notifications(&store, &owner, false, Page::default())
                .await
                .unwrap()
                .len(),
            1
        );
    }

    #[tokio::test]
    async fn notifications_are_private_to_their_user() {
        let (store, owner) = setup().await;
        let other = actor_with(&store, &owner, &[AccessRole::Employee]).await;
        notify_user(&store, owner.organization_id, owner.user_id, "Owner's").await;
        let id = first_id(&store, owner.user_id).await;

        assert!(
            list_notifications(&store, &other, false, Page::default())
                .await
                .unwrap()
                .is_empty()
        );
        assert_eq!(unread_count(&store, &other).await.unwrap(), 0);
        assert!(matches!(
            mark_read(&store, &other, id).await,
            Err(Error::NotFound(_))
        ));
        assert_eq!(unread_count(&store, &owner).await.unwrap(), 1);
    }

    #[tokio::test]
    async fn mark_all_read_counts_changed_rows() {
        let (store, owner) = setup().await;
        for title in ["a", "b", "c"] {
            notify_user(&store, owner.organization_id, owner.user_id, title).await;
        }
        assert_eq!(mark_all_read(&store, &owner).await.unwrap(), 3);
        assert_eq!(mark_all_read(&store, &owner).await.unwrap(), 0);
        assert_eq!(unread_count(&store, &owner).await.unwrap(), 0);
    }

    #[tokio::test]
    async fn list_pages_newest_first() {
        let (store, owner) = setup().await;
        for title in ["first", "second", "third"] {
            notify_user(&store, owner.organization_id, owner.user_id, title).await;
        }
        let page = list_notifications(&store, &owner, false, Page::new(Some(2), Some(0)))
            .await
            .unwrap();
        assert_eq!(page.len(), 2);
        assert_eq!(page[0].title, "third");
        let rest = list_notifications(&store, &owner, false, Page::new(Some(2), Some(2)))
            .await
            .unwrap();
        assert_eq!(rest.len(), 1);
        assert_eq!(rest[0].title, "first");
    }

    #[test]
    fn mail_mode_parses_env_values() {
        assert!(matches!(MailMode::parse(None), MailMode::Log));
        assert!(matches!(MailMode::parse(Some("log")), MailMode::Log));
        assert!(matches!(MailMode::parse(Some("bogus")), MailMode::Log));
        assert!(
            matches!(MailMode::parse(Some("file:out/mail")), MailMode::File(p) if p.as_path() == std::path::Path::new("out/mail"))
        );
        assert!(matches!(
            MailMode::parse(Some("smtp://127.0.0.1:1")),
            MailMode::Smtp(_)
        ));
        assert!(matches!(
            MailMode::parse(Some("smtps://mail.example.com")),
            MailMode::Smtp(_)
        ));
    }

    /// Queues one email for the owner and returns the outbox id.
    async fn queue_email(store: &Store, owner: &Actor, subject: &str) -> Uuid {
        let mut tx = store.begin().await.unwrap();
        notify(
            &mut tx,
            NewNotification {
                organization_id: owner.organization_id,
                user_id: None,
                email_to: Some("person@example.com".into()),
                kind: "test".into(),
                title: subject.into(),
                body: "Hello there".into(),
                link: None,
            },
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        sqlx::query_scalar("SELECT id FROM email_outbox WHERE subject = ?")
            .bind(subject)
            .fetch_one(&store.pool)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn file_mode_writes_eml_with_subject() {
        let (store, owner) = setup().await;
        let id = queue_email(&store, &owner, "Welcome aboard").await;
        let dir = std::env::temp_dir().join(format!("hrms-mail-{}", new_id()));
        let mode = MailMode::File(dir.clone());

        let sent = deliver_pending_emails(&store, &mode, "Open HRMS <no-reply@localhost>")
            .await
            .unwrap();
        assert_eq!(sent, 1);
        let eml = std::fs::read_to_string(dir.join(format!("{id}.eml"))).unwrap();
        assert!(eml.contains("Subject: Welcome aboard"), "{eml}");
        assert!(eml.contains("To: person@example.com"), "{eml}");
        assert!(eml.contains("Hello there"), "{eml}");
        let status: String = sqlx::query_scalar("SELECT status FROM email_outbox WHERE id = ?")
            .bind(id)
            .fetch_one(&store.pool)
            .await
            .unwrap();
        assert_eq!(status, "sent");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn failing_smtp_gives_up_after_five_attempts() {
        let (store, owner) = setup().await;
        let id = queue_email(&store, &owner, "Will fail").await;
        let mode = MailMode::Smtp("smtp://127.0.0.1:1".into());
        let from = "Open HRMS <no-reply@localhost>";

        for expected in 1..=5 {
            assert_eq!(
                deliver_pending_emails(&store, &mode, from).await.unwrap(),
                0
            );
            let (status, attempts, last_error): (String, i64, Option<String>) = sqlx::query_as(
                "SELECT status, attempts, last_error FROM email_outbox WHERE id = ?",
            )
            .bind(id)
            .fetch_one(&store.pool)
            .await
            .unwrap();
            assert_eq!(attempts, expected);
            assert!(last_error.is_some());
            let want = if expected == 5 { "failed" } else { "queued" };
            assert_eq!(status, want, "after attempt {expected}");
        }
        // A failed row is no longer picked up.
        assert_eq!(
            deliver_pending_emails(&store, &mode, from).await.unwrap(),
            0
        );
        let attempts: i64 = sqlx::query_scalar("SELECT attempts FROM email_outbox WHERE id = ?")
            .bind(id)
            .fetch_one(&store.pool)
            .await
            .unwrap();
        assert_eq!(attempts, 5);
    }

    #[tokio::test]
    async fn admin_list_filters_by_status_and_requires_org_write() {
        let (store, owner) = setup().await;
        let employee = actor_with(&store, &owner, &[AccessRole::Employee]).await;
        queue_email(&store, &owner, "Queued one").await;
        let failed_id = queue_email(&store, &owner, "Failed one").await;
        sqlx::query("UPDATE email_outbox SET status = 'failed', attempts = 5, last_error = 'boom' WHERE id = ?")
            .bind(failed_id)
            .execute(&store.pool)
            .await
            .unwrap();

        let failed = list_email_outbox(&store, &owner, Some(EmailStatus::Failed))
            .await
            .unwrap();
        assert_eq!(failed.len(), 1);
        assert_eq!(failed[0].subject, "Failed one");
        assert_eq!(failed[0].last_error.as_deref(), Some("boom"));
        assert_eq!(
            list_email_outbox(&store, &owner, None).await.unwrap().len(),
            2
        );
        assert!(matches!(
            list_email_outbox(&store, &employee, None).await,
            Err(Error::Forbidden(_))
        ));
    }

    #[tokio::test]
    async fn retry_requeues_failed_and_refuses_sent() {
        let (store, owner) = setup().await;
        let employee = actor_with(&store, &owner, &[AccessRole::Employee]).await;
        let id = queue_email(&store, &owner, "Retry me").await;
        sqlx::query("UPDATE email_outbox SET status = 'failed', attempts = 5, last_error = 'x' WHERE id = ?")
            .bind(id)
            .execute(&store.pool)
            .await
            .unwrap();

        assert!(matches!(
            retry_email(&store, &employee, id).await,
            Err(Error::Forbidden(_))
        ));
        let item = retry_email(&store, &owner, id).await.unwrap();
        assert_eq!(item.status, EmailStatus::Queued);
        assert_eq!(item.attempts, 0);
        assert!(item.last_error.is_none());
        let audited: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM audit_log WHERE action = 'retry' AND entity_type = 'email_outbox'",
        )
        .fetch_one(&store.pool)
        .await
        .unwrap();
        assert_eq!(audited, 1);

        sqlx::query("UPDATE email_outbox SET status = 'sent' WHERE id = ?")
            .bind(id)
            .execute(&store.pool)
            .await
            .unwrap();
        assert!(matches!(
            retry_email(&store, &owner, id).await,
            Err(Error::Conflict(_))
        ));
        let other_org = setup().await.1;
        assert!(matches!(
            retry_email(&store, &other_org, id).await,
            Err(Error::NotFound(_))
        ));
    }
}
