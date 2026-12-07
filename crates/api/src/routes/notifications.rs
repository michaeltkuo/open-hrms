//! WP-202: in-app notifications (own rows only) and the admin email outbox view.
use axum::extract::{Path, Query, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use hrms_core::notifications::{EmailOutboxItem, EmailStatus, Notification, Page};
use hrms_core::{Error, FieldError};
use hrms_store::notifications as store;
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::AppState;
use crate::error::ApiResult;
use crate::extract::Auth;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/notifications", get(list))
        .route("/notifications/unread-count", get(unread_count))
        .route("/notifications/read-all", post(read_all))
        .route("/notifications/{id}/read", post(mark_read))
        .route("/email-outbox", get(list_outbox))
        .route("/email-outbox/{id}/retry", post(retry_outbox))
}

#[derive(Deserialize)]
struct ListQuery {
    #[serde(default)]
    unread: bool,
    limit: Option<i64>,
    offset: Option<i64>,
}

async fn list(
    State(s): State<AppState>,
    Auth(a): Auth,
    Query(q): Query<ListQuery>,
) -> ApiResult<Json<Vec<Notification>>> {
    let page = Page::new(q.limit, q.offset);
    Ok(Json(
        store::list_notifications(&s.store, &a, q.unread, page).await?,
    ))
}

async fn unread_count(State(s): State<AppState>, Auth(a): Auth) -> ApiResult<Json<Value>> {
    let count = store::unread_count(&s.store, &a).await?;
    Ok(Json(json!({ "count": count })))
}

async fn read_all(State(s): State<AppState>, Auth(a): Auth) -> ApiResult<Json<Value>> {
    let updated = store::mark_all_read(&s.store, &a).await?;
    Ok(Json(json!({ "updated": updated })))
}

async fn mark_read(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Notification>> {
    Ok(Json(store::mark_read(&s.store, &a, id).await?))
}

#[derive(Deserialize)]
struct OutboxQuery {
    status: Option<String>,
}

async fn list_outbox(
    State(s): State<AppState>,
    Auth(a): Auth,
    Query(q): Query<OutboxQuery>,
) -> ApiResult<Json<Vec<EmailOutboxItem>>> {
    let status = match q.status.as_deref() {
        None => None,
        Some(v) => Some(EmailStatus::parse(v).ok_or_else(|| {
            Error::Validation(vec![FieldError::new(
                "status",
                "must be one of queued, sent, failed",
            )])
        })?),
    };
    Ok(Json(store::list_email_outbox(&s.store, &a, status).await?))
}

async fn retry_outbox(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<EmailOutboxItem>> {
    Ok(Json(store::retry_email(&s.store, &a, id).await?))
}

#[cfg(test)]
mod tests {
    use crate::testing::TestApp;
    use hrms_core::auth::{AccessRole, Actor};
    use hrms_core::notifications::NewNotification;
    use hrms_store::notifications::notify;
    use serde_json::json;
    use uuid::Uuid;

    async fn actor_of(app: &TestApp, token: &str) -> Actor {
        hrms_store::users::authenticate(&app.state.store, token)
            .await
            .unwrap()
    }

    /// Writes one in-app notification for `user_id` (with a link) directly through the store.
    async fn notify_user(app: &TestApp, owner: &Actor, user_id: Uuid, title: &str) {
        let mut tx = app.state.store.begin().await.unwrap();
        notify(
            &mut tx,
            NewNotification {
                organization_id: owner.organization_id,
                user_id: Some(user_id),
                email_to: None,
                kind: "test".into(),
                title: title.into(),
                body: "Body".into(),
                link: Some("/pending-actions".into()),
            },
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }

    /// The id of the notification titled `title` in the list seen with `token`.
    async fn id_titled(app: &TestApp, token: &str, title: &str) -> String {
        let (_, body) = app.get_as("/api/v1/notifications", token).await;
        body.as_array()
            .unwrap()
            .iter()
            .find(|n| n["title"] == title)
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string()
    }

    #[tokio::test]
    async fn list_count_read_and_read_all_over_http() {
        let app = TestApp::new().await;
        let owner = actor_of(&app, &app.token).await;
        for title in ["One", "Two", "Three"] {
            notify_user(&app, &owner, owner.user_id, title).await;
        }

        let (status, body) = app.get("/api/v1/notifications").await;
        assert_eq!(status, 200);
        assert_eq!(body.as_array().unwrap().len(), 3);
        assert_eq!(body[0]["title"], "Three");
        assert_eq!(body[0]["link"], "/pending-actions");

        let (status, body) = app.get("/api/v1/notifications/unread-count").await;
        assert_eq!(status, 200);
        assert_eq!(body["count"], 3);

        let (_, page) = app.get("/api/v1/notifications?limit=1&offset=1").await;
        assert_eq!(page.as_array().unwrap().len(), 1);
        assert_eq!(page[0]["title"], "Two");

        let id = id_titled(&app, &app.token, "Two").await;
        let (status, body) = app
            .post(&format!("/api/v1/notifications/{id}/read"), json!({}))
            .await;
        assert_eq!(status, 200, "{body}");
        assert!(body["read_at"].is_string());

        let (_, unread) = app.get("/api/v1/notifications?unread=true").await;
        assert_eq!(unread.as_array().unwrap().len(), 2);

        let (status, body) = app.post("/api/v1/notifications/read-all", json!({})).await;
        assert_eq!(status, 200);
        assert_eq!(body["updated"], 2);
        let (_, body) = app.get("/api/v1/notifications/unread-count").await;
        assert_eq!(body["count"], 0);
    }

    #[tokio::test]
    async fn another_users_notification_is_not_found() {
        let app = TestApp::new().await;
        let owner = actor_of(&app, &app.token).await;
        let other_token = app.token_for(&[AccessRole::Employee.as_str()]).await;
        let other = actor_of(&app, &other_token).await;
        notify_user(&app, &owner, other.user_id, "Theirs").await;
        let id = id_titled(&app, &other_token, "Theirs").await;

        let (status, body) = app
            .post(&format!("/api/v1/notifications/{id}/read"), json!({}))
            .await;
        assert_eq!(status, 404, "{body}");
        assert_eq!(body["error"]["code"], "not_found");

        let (_, count) = app.get("/api/v1/notifications/unread-count").await;
        assert_eq!(count["count"], 0);
    }

    #[tokio::test]
    async fn notification_routes_require_a_token() {
        let app = TestApp::new().await;
        let (status, _) = app.get_as("/api/v1/notifications", "hrms_bad").await;
        assert_eq!(status, 401);
    }

    #[tokio::test]
    async fn email_outbox_lists_and_retries_for_org_write_only() {
        let app = TestApp::new().await;
        let owner = actor_of(&app, &app.token).await;
        let mut tx = app.state.store.begin().await.unwrap();
        notify(
            &mut tx,
            NewNotification {
                organization_id: owner.organization_id,
                user_id: None,
                email_to: Some("person@example.com".into()),
                kind: "test".into(),
                title: "Stuck".into(),
                body: "Body".into(),
                link: None,
            },
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        sqlx::query(
            "UPDATE email_outbox SET status = 'failed', attempts = 5, last_error = 'refused' WHERE subject = 'Stuck'",
        )
        .execute(&app.state.store.pool)
        .await
        .unwrap();
        let id: Uuid = sqlx::query_scalar("SELECT id FROM email_outbox WHERE subject = 'Stuck'")
            .fetch_one(&app.state.store.pool)
            .await
            .unwrap();

        let (status, body) = app.get("/api/v1/email-outbox?status=failed").await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body.as_array().unwrap().len(), 1);
        assert_eq!(body[0]["to"], "person@example.com");
        assert_eq!(body[0]["status"], "failed");
        assert!(body[0].get("body").is_none());

        let (status, body) = app.get("/api/v1/email-outbox?status=bounced").await;
        assert_eq!(status, 422, "{body}");
        assert_eq!(body["error"]["fields"][0]["field"], "status");

        let employee = app.token_for(&[AccessRole::Employee.as_str()]).await;
        let (status, _) = app.get_as("/api/v1/email-outbox", &employee).await;
        assert_eq!(status, 403);
        let (status, _) = app
            .post_as(
                &format!("/api/v1/email-outbox/{id}/retry"),
                &employee,
                json!({}),
            )
            .await;
        assert_eq!(status, 403);

        let (status, body) = app
            .post(&format!("/api/v1/email-outbox/{id}/retry"), json!({}))
            .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["status"], "queued");
        assert_eq!(body["attempts"], 0);
        assert!(body["last_error"].is_null());

        let (status, _) = app
            .post(
                &format!("/api/v1/email-outbox/{}/retry", Uuid::now_v7()),
                json!({}),
            )
            .await;
        assert_eq!(status, 404);
    }
}
