//! Terminology overrides and starter kits (WP-508). Thin handlers over `hrms_store::terminology`.
use axum::Router;
use axum::extract::State;
use axum::routing::{get, post, put};
use hrms_core::terminology::{SetTerm, StarterKitInstall, StarterKitSummary, Term};
use hrms_store::terminology as store;

use crate::AppState;
use crate::error::ApiResult;
use crate::extract::{Auth, Json, Path};

type Out<T> = ApiResult<axum::Json<T>>;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/terms", get(list_terms))
        .route("/terms/{key}", put(set_term).delete(reset_term))
        .route("/starter-kits", get(list_starter_kits))
        .route("/starter-kits/{key}/install", post(install_starter_kit))
}

async fn list_terms(State(s): State<AppState>, Auth(a): Auth) -> Out<Vec<Term>> {
    Ok(axum::Json(store::get_terms(&s.store, &a).await?))
}

async fn set_term(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(key): Path<String>,
    Json(i): Json<SetTerm>,
) -> Out<Term> {
    Ok(axum::Json(store::set_term(&s.store, &a, &key, i).await?))
}

async fn reset_term(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(key): Path<String>,
) -> Out<Term> {
    Ok(axum::Json(store::reset_term(&s.store, &a, &key).await?))
}

async fn list_starter_kits(
    State(_s): State<AppState>,
    Auth(_a): Auth,
) -> Out<Vec<StarterKitSummary>> {
    Ok(axum::Json(store::list_starter_kits()))
}

async fn install_starter_kit(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(key): Path<String>,
) -> Out<StarterKitInstall> {
    Ok(axum::Json(
        store::install_starter_kit(&s.store, &a, &key).await?,
    ))
}

#[cfg(test)]
mod tests {
    use crate::testing::TestApp;
    use serde_json::json;

    #[tokio::test]
    async fn terms_over_http() {
        let app = TestApp::new().await;
        let (status, body) = app.get("/api/v1/terms").await;
        assert_eq!(status, 200);
        assert_eq!(body.as_array().unwrap().len(), 12);

        let (status, body) = app
            .request(
                axum::http::Method::PUT,
                "/api/v1/terms/event",
                &app.token,
                Some(json!({ "singular": "Wedding", "plural": "Weddings" })),
            )
            .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["singular"], "Wedding");
        assert_eq!(body["custom"], true);

        let (status, body) = app
            .request(
                axum::http::Method::PUT,
                "/api/v1/terms/planet",
                &app.token,
                Some(json!({ "singular": "Planet", "plural": "Planets" })),
            )
            .await;
        assert_eq!(status, 422);
        assert_eq!(body["error"]["code"], "validation");

        let (status, body) = app
            .request(
                axum::http::Method::PUT,
                "/api/v1/terms/event",
                &app.token,
                Some(json!({ "singular": "Wedding", "plural": "Weddings", "extra": 1 })),
            )
            .await;
        assert_eq!(status, 422, "{body}");

        let (status, body) = app
            .request(
                axum::http::Method::DELETE,
                "/api/v1/terms/event",
                &app.token,
                None,
            )
            .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["singular"], "Event");
        assert_eq!(body["custom"], false);
    }

    #[tokio::test]
    async fn starter_kits_over_http() {
        let app = TestApp::new().await;
        let (status, body) = app.get("/api/v1/starter-kits").await;
        assert_eq!(status, 200);
        assert_eq!(body.as_array().unwrap().len(), 3);
        assert_eq!(body[0]["key"], "events_studio");

        let (status, body) = app
            .post("/api/v1/starter-kits/events_studio/install", json!({}))
            .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["roles_created"], 4);
        assert_eq!(body["terms_set"], 1);

        let (status, body) = app
            .post("/api/v1/starter-kits/events_studio/install", json!({}))
            .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["roles_skipped"], 4);

        let (status, _) = app
            .post("/api/v1/starter-kits/nope/install", json!({}))
            .await;
        assert_eq!(status, 404);
    }

    #[tokio::test]
    async fn non_admin_cannot_write_terms() {
        let app = TestApp::new().await;
        let manager = app.token_for(&["manager"]).await;
        let (status, _) = app
            .request(
                axum::http::Method::PUT,
                "/api/v1/terms/event",
                &manager,
                Some(json!({ "singular": "Wedding", "plural": "Weddings" })),
            )
            .await;
        assert_eq!(status, 403);
        let (status, _) = app
            .post_as(
                "/api/v1/starter-kits/retail_store/install",
                &manager,
                json!({}),
            )
            .await;
        assert_eq!(status, 403);
        let (status, _) = app.get_as("/api/v1/terms", &manager).await;
        assert_eq!(status, 200);
    }
}
