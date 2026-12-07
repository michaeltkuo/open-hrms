//! Document templates and preview (v0.2 WP-209). Thin handlers over `hrms_store::templates`.
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use hrms_core::templates::*;
use hrms_core::{Error, FieldError};
use hrms_store::templates as store;
use serde::Deserialize;
use uuid::Uuid;

use crate::AppState;
use crate::error::{ApiError, ApiResult};
use crate::extract::{Auth, Json};

type Out<T> = ApiResult<axum::Json<T>>;
type Created<T> = ApiResult<(StatusCode, axum::Json<T>)>;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/templates", get(list_templates).post(create_template))
        .route("/templates/defaults", post(install_defaults))
        .route("/templates/preview", post(preview))
        .route("/templates/{id}", get(get_template).patch(update_template))
}

/// Query string for the list route. Parsed by hand so bad values get the standard 422 shape.
#[derive(Deserialize)]
struct ListQuery {
    kind: Option<String>,
    active: Option<String>,
}

fn invalid(field: &str, message: &str) -> ApiError {
    ApiError(Error::Validation(vec![FieldError::new(field, message)]))
}

async fn list_templates(
    State(s): State<AppState>,
    Auth(a): Auth,
    Query(q): Query<ListQuery>,
) -> Out<Vec<Template>> {
    let kind = match q.kind.as_deref().filter(|k| !k.is_empty()) {
        None => None,
        Some(k) => Some(
            TemplateKind::parse(k)
                .ok_or_else(|| invalid("kind", "must be offer_letter or contractor_agreement"))?,
        ),
    };
    let active = match q.active.as_deref().filter(|v| !v.is_empty()) {
        None => None,
        Some("true") => Some(true),
        Some("false") => Some(false),
        Some(_) => return Err(invalid("active", "must be true or false")),
    };
    Ok(axum::Json(
        store::list_templates(&s.store, &a, kind, active).await?,
    ))
}

async fn create_template(
    State(s): State<AppState>,
    Auth(a): Auth,
    Json(i): Json<NewTemplate>,
) -> Created<Template> {
    Ok((
        StatusCode::CREATED,
        axum::Json(store::create_template(&s.store, &a, i).await?),
    ))
}

async fn get_template(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<Template> {
    Ok(axum::Json(store::get_template(&s.store, &a, id).await?))
}

async fn update_template(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    Json(i): Json<UpdateTemplate>,
) -> Out<Template> {
    Ok(axum::Json(
        store::update_template(&s.store, &a, id, i).await?,
    ))
}

async fn install_defaults(State(s): State<AppState>, Auth(a): Auth) -> Created<Vec<Template>> {
    Ok((
        StatusCode::CREATED,
        axum::Json(store::install_defaults(&s.store, &a).await?),
    ))
}

/// Request body for the preview route.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PreviewInput {
    body: String,
}

async fn preview(
    State(s): State<AppState>,
    Auth(a): Auth,
    Json(i): Json<PreviewInput>,
) -> Out<serde_json::Value> {
    let html = store::preview(&s.store, &a, &i.body).await?;
    Ok(axum::Json(serde_json::json!({ "html": html })))
}

#[cfg(test)]
mod tests {
    use crate::testing::TestApp;
    use serde_json::json;

    const OFFER_BODY: &str = "# Offer\n\nHi {{ candidate.full_name }}";

    async fn create(app: &TestApp, name: &str) -> String {
        let (status, body) = app
            .post(
                "/api/v1/templates",
                json!({ "kind": "offer_letter", "name": name, "body": OFFER_BODY }),
            )
            .await;
        assert_eq!(status, 201, "{body}");
        body["id"].as_str().unwrap().to_string()
    }

    #[tokio::test]
    async fn create_get_list_update_over_http() {
        let app = TestApp::new().await;
        let id = create(&app, "Standard").await;

        let (status, body) = app.get(&format!("/api/v1/templates/{id}")).await;
        assert_eq!(status, 200);
        assert_eq!(body["kind"], "offer_letter");
        assert_eq!(body["name"], "Standard");

        let (status, body) = app
            .patch(
                &format!("/api/v1/templates/{id}"),
                json!({ "name": "Renamed", "active": false }),
            )
            .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["name"], "Renamed");
        assert_eq!(body["active"], false);

        let (status, body) = app.get("/api/v1/templates").await;
        assert_eq!(status, 200);
        assert_eq!(body.as_array().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn list_filters_and_rejects_bad_values() {
        let app = TestApp::new().await;
        create(&app, "Standard").await;
        app.post(
            "/api/v1/templates",
            json!({ "kind": "contractor_agreement", "name": "Contract", "body": "Terms" }),
        )
        .await;

        let (_, body) = app.get("/api/v1/templates?kind=contractor_agreement").await;
        assert_eq!(body.as_array().unwrap().len(), 1);
        let (_, body) = app.get("/api/v1/templates?active=false").await;
        assert!(body.as_array().unwrap().is_empty());

        let (status, body) = app.get("/api/v1/templates?kind=nope").await;
        assert_eq!(status, 422);
        assert_eq!(body["error"]["fields"][0]["field"], "kind");
        let (status, body) = app.get("/api/v1/templates?active=maybe").await;
        assert_eq!(status, 422);
        assert_eq!(body["error"]["fields"][0]["field"], "active");
    }

    #[tokio::test]
    async fn create_validation_conflict_and_permission() {
        let app = TestApp::new().await;
        let (status, body) = app
            .post(
                "/api/v1/templates",
                json!({ "kind": "offer_letter", "name": "Bad", "body": "{{ nope }}" }),
            )
            .await;
        assert_eq!(status, 422, "{body}");
        assert_eq!(body["error"]["code"], "validation");
        assert_eq!(body["error"]["fields"][0]["field"], "body");

        create(&app, "Standard").await;
        let (status, body) = app
            .post(
                "/api/v1/templates",
                json!({ "kind": "offer_letter", "name": "standard", "body": "x" }),
            )
            .await;
        assert_eq!(status, 409, "{body}");
        assert_eq!(body["error"]["code"], "conflict");

        let manager = app.token_for(&["manager"]).await;
        let (status, _) = app
            .post_as(
                "/api/v1/templates",
                &manager,
                json!({ "kind": "offer_letter", "name": "Mine", "body": "x" }),
            )
            .await;
        assert_eq!(status, 403);
        let (status, _) = app.get_as("/api/v1/templates", &manager).await;
        assert_eq!(status, 403);
    }

    #[tokio::test]
    async fn payroll_admin_reads_but_cannot_write() {
        let app = TestApp::new().await;
        let id = create(&app, "Standard").await;
        let payroll = app.token_for(&["payroll_admin"]).await;
        let (status, _) = app
            .get_as(&format!("/api/v1/templates/{id}"), &payroll)
            .await;
        assert_eq!(status, 200);
        let (status, _) = app
            .request(
                axum::http::Method::PATCH,
                &format!("/api/v1/templates/{id}"),
                &payroll,
                Some(json!({ "active": false })),
            )
            .await;
        assert_eq!(status, 403);
    }

    #[tokio::test]
    async fn get_unknown_template_is_404() {
        let app = TestApp::new().await;
        let (status, body) = app
            .get(&format!("/api/v1/templates/{}", hrms_core::ids::new_id()))
            .await;
        assert_eq!(status, 404, "{body}");
    }

    #[tokio::test]
    async fn install_defaults_twice() {
        let app = TestApp::new().await;
        let (status, body) = app.post("/api/v1/templates/defaults", json!({})).await;
        assert_eq!(status, 201, "{body}");
        assert_eq!(body.as_array().unwrap().len(), 2);
        let (status, body) = app.post("/api/v1/templates/defaults", json!({})).await;
        assert_eq!(status, 201);
        assert!(body.as_array().unwrap().is_empty());
    }

    #[tokio::test]
    async fn preview_returns_html_page() {
        let app = TestApp::new().await;
        let (status, body) = app
            .post("/api/v1/templates/preview", json!({ "body": OFFER_BODY }))
            .await;
        assert_eq!(status, 200, "{body}");
        let html = body["html"].as_str().unwrap();
        assert!(html.contains("<h1>Offer</h1>"));
        assert!(html.contains("Hi Jane Doe"));

        let (status, body) = app
            .post("/api/v1/templates/preview", json!({ "body": "{{ nope }}" }))
            .await;
        assert_eq!(status, 422, "{body}");

        let (status, _) = app
            .post(
                "/api/v1/templates/preview",
                json!({ "body": "x", "extra": 1 }),
            )
            .await;
        assert_eq!(status, 422);

        let manager = app.token_for(&["manager"]).await;
        let (status, _) = app
            .post_as(
                "/api/v1/templates/preview",
                &manager,
                json!({ "body": "x" }),
            )
            .await;
        assert_eq!(status, 403);
    }
}
