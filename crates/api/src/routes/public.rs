//! Public offer links (WP-210). No bearer token: the one-time link token in the path is the
//! credential. Accepting records the candidate's IP and user agent with the signature.
use axum::Router;
use axum::extract::State;
use axum::routing::{get, post};
use hrms_core::offers::{AcceptResult, PublicOffer};
use hrms_core::signatures::SignInput;
use hrms_store::offers as store;
use serde::{Deserialize, Serialize};

use crate::AppState;
use crate::client_info::ClientInfo;
use crate::error::ApiResult;
use crate::extract::{Json, Path};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/public/offers/{token}", get(view_offer))
        .route("/public/offers/{token}/accept", post(accept_offer))
        .route("/public/offers/{token}/decline", post(decline_offer))
}

/// Body of `POST /public/offers/{token}/decline`. The reason is optional.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DeclineBody {
    reason: Option<String>,
}

/// Answer to a decline.
#[derive(Serialize)]
struct DeclineOut {
    status: &'static str,
}

async fn view_offer(
    State(s): State<AppState>,
    Path(token): Path<String>,
) -> ApiResult<axum::Json<PublicOffer>> {
    Ok(axum::Json(store::public_view(&s.store, &token).await?))
}

async fn accept_offer(
    State(s): State<AppState>,
    Path(token): Path<String>,
    client: ClientInfo,
    Json(sign): Json<SignInput>,
) -> ApiResult<axum::Json<AcceptResult>> {
    Ok(axum::Json(
        store::public_accept(&s.store, &token, sign, (client.ip, client.user_agent)).await?,
    ))
}

async fn decline_offer(
    State(s): State<AppState>,
    Path(token): Path<String>,
    Json(b): Json<DeclineBody>,
) -> ApiResult<axum::Json<DeclineOut>> {
    store::public_decline(&s.store, &token, b.reason).await?;
    Ok(axum::Json(DeclineOut { status: "declined" }))
}

#[cfg(test)]
mod tests {
    use crate::routes::offers::tests::{link_token, seed_offer};
    use crate::testing::TestApp;
    use serde_json::json;

    #[tokio::test]
    async fn candidate_views_and_accepts_over_http() {
        let app = TestApp::new().await;
        let id = seed_offer(&app, "ada@example.com").await;
        let (s, body) = app
            .post(&format!("/api/v1/offers/{id}/send"), json!({}))
            .await;
        assert_eq!(s, 200, "{body}");
        let token = link_token(&app, "ada@example.com").await;

        let (s, view) = app.get(&format!("/api/v1/public/offers/{token}")).await;
        assert_eq!(s, 200, "{view}");
        assert_eq!(view["candidate_name"], "Ada Lovelace");
        assert!(
            view["letter_html"]
                .as_str()
                .unwrap()
                .contains("Dear Ada Lovelace")
        );
        assert!(
            view["consent_text"]
                .as_str()
                .unwrap()
                .contains("electronically")
        );

        let (s, err) = app
            .request(
                axum::http::Method::POST,
                &format!("/api/v1/public/offers/{token}/accept"),
                "",
                Some(json!({ "typed_name": "Grace Hopper", "consent": true })),
            )
            .await;
        assert_eq!(s, 422, "{err}");

        let (s, out) = app
            .request(
                axum::http::Method::POST,
                &format!("/api/v1/public/offers/{token}/accept"),
                "",
                Some(json!({ "typed_name": "Ada Lovelace", "consent": true })),
            )
            .await;
        assert_eq!(s, 200, "{out}");
        assert!(out["signature_id"].is_string());
        assert!(out["document_id"].is_string());

        let (s, _) = app.get(&format!("/api/v1/public/offers/{token}")).await;
        assert_eq!(s, 404, "a used link is not found");
        let (s, _) = app.get("/api/v1/public/offers/not-a-real-token").await;
        assert_eq!(s, 404);

        let (_, offer) = app.get(&format!("/api/v1/offers/{id}")).await;
        assert_eq!(offer["status"], "accepted");
        assert!(offer["worker_id"].is_string());
    }

    #[tokio::test]
    async fn candidate_declines_over_http() {
        let app = TestApp::new().await;
        let id = seed_offer(&app, "ada@example.com").await;
        let (s, _) = app
            .post(&format!("/api/v1/offers/{id}/send"), json!({}))
            .await;
        assert_eq!(s, 200);
        let token = link_token(&app, "ada@example.com").await;

        let (s, out) = app
            .post(
                &format!("/api/v1/public/offers/{token}/decline"),
                json!({ "reason": "Accepted elsewhere" }),
            )
            .await;
        assert_eq!(s, 200, "{out}");
        assert_eq!(out["status"], "declined");
        let (_, offer) = app.get(&format!("/api/v1/offers/{id}")).await;
        assert_eq!(offer["status"], "declined");
        assert_eq!(offer["decline_reason"], "Accepted elsewhere");
        let (s, _) = app.get(&format!("/api/v1/public/offers/{token}")).await;
        assert_eq!(s, 404);
    }

    #[tokio::test]
    async fn voided_offer_link_is_not_found() {
        let app = TestApp::new().await;
        let id = seed_offer(&app, "ada@example.com").await;
        let (s, _) = app
            .post(&format!("/api/v1/offers/{id}/send"), json!({}))
            .await;
        assert_eq!(s, 200);
        let token = link_token(&app, "ada@example.com").await;
        let (s, _) = app
            .post(
                &format!("/api/v1/offers/{id}/void"),
                json!({ "reason": "Withdrawn" }),
            )
            .await;
        assert_eq!(s, 200);
        let (s, _) = app.get(&format!("/api/v1/public/offers/{token}")).await;
        assert_eq!(s, 404);
    }
}
