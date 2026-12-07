//! Webhook subscriptions, secret rotation, delivery history and test events (WP-309).
//! Every route is human-only (`WebhooksManage`); agent tokens get 403.
use axum::Router;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use hrms_core::webhooks::*;
use hrms_store::webhooks as store;
use uuid::Uuid;

use crate::AppState;
use crate::error::ApiResult;
use crate::extract::{Auth, Json, Path};

type Out<T> = ApiResult<axum::Json<T>>;
type Created<T> = ApiResult<(StatusCode, axum::Json<T>)>;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/webhooks",
            get(list_subscriptions).post(create_subscription),
        )
        .route(
            "/webhooks/{id}",
            get(get_subscription).patch(update_subscription),
        )
        .route("/webhooks/{id}/rotate-secret", post(rotate_secret))
        .route("/webhooks/{id}/deliveries", get(list_deliveries))
        .route("/webhooks/{id}/test", post(send_test))
}

async fn list_subscriptions(
    State(s): State<AppState>,
    Auth(a): Auth,
) -> Out<Vec<WebhookSubscription>> {
    Ok(axum::Json(store::list_subscriptions(&s.store, &a).await?))
}

async fn create_subscription(
    State(s): State<AppState>,
    Auth(a): Auth,
    Json(i): Json<NewWebhookSubscription>,
) -> Created<CreatedWebhookSubscription> {
    Ok((
        StatusCode::CREATED,
        axum::Json(store::create_subscription(&s.store, &a, i).await?),
    ))
}

async fn get_subscription(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<WebhookSubscription> {
    Ok(axum::Json(store::get_subscription(&s.store, &a, id).await?))
}

async fn update_subscription(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    Json(i): Json<UpdateWebhookSubscription>,
) -> Out<WebhookSubscription> {
    Ok(axum::Json(
        store::update_subscription(&s.store, &a, id, i).await?,
    ))
}

async fn rotate_secret(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<CreatedWebhookSubscription> {
    Ok(axum::Json(store::rotate_secret(&s.store, &a, id).await?))
}

async fn list_deliveries(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<Vec<WebhookDelivery>> {
    Ok(axum::Json(store::list_deliveries(&s.store, &a, id).await?))
}

async fn send_test(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> ApiResult<(StatusCode, axum::Json<serde_json::Value>)> {
    store::send_test(&s.store, &a, id).await?;
    Ok((
        StatusCode::ACCEPTED,
        axum::Json(serde_json::json!({ "event": "webhook.test" })),
    ))
}

#[cfg(test)]
mod tests {
    use crate::testing::TestApp;
    use serde_json::json;

    /// An agent token for the owner, created through the API.
    async fn agent_token(app: &TestApp) -> String {
        let (s, t) = app
            .post(
                "/api/v1/tokens",
                json!({ "name": "claude", "actor_type": "agent" }),
            )
            .await;
        assert_eq!(s, 201, "{t}");
        t["token"].as_str().unwrap().to_string()
    }

    #[tokio::test]
    async fn create_returns_secret_once_and_get_does_not() {
        let app = TestApp::new().await;
        let (status, body) = app
            .post(
                "/api/v1/webhooks",
                json!({ "url": "https://hooks.example.com/hrms", "events": ["shift.claimed"] }),
            )
            .await;
        assert_eq!(status, 201, "{body}");
        let secret = body["secret"].as_str().unwrap().to_string();
        assert_eq!(secret.len(), 64);
        assert_eq!(body["active"], true);
        let id = body["id"].as_str().unwrap().to_string();

        let (status, body) = app.get(&format!("/api/v1/webhooks/{id}")).await;
        assert_eq!(status, 200);
        assert!(body.get("secret").is_none(), "{body}");
        assert_eq!(body["url"], "https://hooks.example.com/hrms");

        let (status, body) = app.get("/api/v1/webhooks").await;
        assert_eq!(status, 200);
        assert_eq!(body.as_array().unwrap().len(), 1);
        assert!(body[0].get("secret").is_none());
    }

    #[tokio::test]
    async fn agents_are_forbidden() {
        let app = TestApp::new().await;
        let agent = agent_token(&app).await;
        let (status, body) = app
            .post_as(
                "/api/v1/webhooks",
                &agent,
                json!({ "url": "https://a.example.com/h", "events": ["*"] }),
            )
            .await;
        assert_eq!(status, 403, "{body}");
        let (status, _) = app.get_as("/api/v1/webhooks", &agent).await;
        assert_eq!(status, 403);
    }

    #[tokio::test]
    async fn bad_url_is_422_with_field() {
        let app = TestApp::new().await;
        let (status, body) = app
            .post(
                "/api/v1/webhooks",
                json!({ "url": "ftp://files.example.com/x", "events": ["*"] }),
            )
            .await;
        assert_eq!(status, 422, "{body}");
        assert_eq!(body["error"]["code"], "validation");
        assert_eq!(body["error"]["fields"][0]["field"], "url");
    }

    #[tokio::test]
    async fn unknown_fields_are_rejected() {
        let app = TestApp::new().await;
        let (status, _) = app
            .post(
                "/api/v1/webhooks",
                json!({ "url": "https://a.example.com/h", "events": ["*"], "secret": "mine" }),
            )
            .await;
        assert_eq!(status, 422);
    }

    #[tokio::test]
    async fn patch_disables_and_rotate_returns_a_new_secret() {
        let app = TestApp::new().await;
        let (_, created) = app
            .post(
                "/api/v1/webhooks",
                json!({ "url": "https://a.example.com/h", "events": ["*"] }),
            )
            .await;
        let id = created["id"].as_str().unwrap().to_string();
        let old = created["secret"].as_str().unwrap().to_string();

        let (status, body) = app
            .patch(
                &format!("/api/v1/webhooks/{id}"),
                json!({ "active": false }),
            )
            .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["active"], false);

        let (status, body) = app
            .post(&format!("/api/v1/webhooks/{id}/rotate-secret"), json!({}))
            .await;
        assert_eq!(status, 200, "{body}");
        assert_ne!(body["secret"].as_str().unwrap(), old);
    }

    #[tokio::test]
    async fn deliveries_and_test_event() {
        let app = TestApp::new().await;
        let (_, created) = app
            .post(
                "/api/v1/webhooks",
                json!({ "url": "http://127.0.0.1:1/h", "events": ["webhook.test"] }),
            )
            .await;
        let id = created["id"].as_str().unwrap().to_string();

        let (status, body) = app.get(&format!("/api/v1/webhooks/{id}/deliveries")).await;
        assert_eq!(status, 200);
        assert_eq!(body, json!([]));

        let (status, body) = app
            .post(&format!("/api/v1/webhooks/{id}/test"), json!({}))
            .await;
        assert_eq!(status, 202, "{body}");
        assert_eq!(body["event"], "webhook.test");

        let (status, _) = app
            .get(&format!(
                "/api/v1/webhooks/{}/deliveries",
                uuid::Uuid::now_v7()
            ))
            .await;
        assert_eq!(status, 404);
    }
}
