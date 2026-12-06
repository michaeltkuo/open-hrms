//! Notifications and the email outbox (v0.2 scaffold). WP-202 adds listing, read marks and delivery.
//! `notify`, `notify_permission_holders` and `public_url` are used by other modules: keep their signatures.
use hrms_core::Result;
use hrms_core::auth::{AccessRole, Permission};
use hrms_core::ids::new_id;
use hrms_core::notifications::NewNotification;
use uuid::Uuid;

use crate::db::{Tx, db_err, now};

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::setup;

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
}
