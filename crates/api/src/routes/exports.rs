//! Export profiles and the pay-entry worksheet (WP-406). Thin handlers over `hrms_store::exports`.
use axum::Router;
use axum::extract::State;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use hrms_core::exports::*;
use hrms_store::exports as store;
use serde::Deserialize;
use uuid::Uuid;

use crate::AppState;
use crate::error::{ApiError, ApiResult};
use crate::extract::{Auth, Json, Path, Query};

type Out<T> = ApiResult<axum::Json<T>>;
type Created<T> = ApiResult<(StatusCode, axum::Json<T>)>;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/export-profiles", get(list_profiles).post(create_profile))
        .route(
            "/export-profiles/{id}",
            get(get_profile).patch(update_profile),
        )
        .route("/pay-runs/{id}/export", get(export_run))
        .route("/pay-runs/{id}/worksheet", get(worksheet))
}

/// `GET /pay-runs/{id}/export?profile_id=`.
#[derive(Deserialize)]
struct ExportQuery {
    profile_id: Uuid,
}

async fn list_profiles(State(s): State<AppState>, Auth(a): Auth) -> Out<Vec<ExportProfile>> {
    Ok(axum::Json(store::list_profiles(&s.store, &a).await?))
}

async fn create_profile(
    State(s): State<AppState>,
    Auth(a): Auth,
    Json(i): Json<NewExportProfile>,
) -> Created<ExportProfile> {
    Ok((
        StatusCode::CREATED,
        axum::Json(store::create_profile(&s.store, &a, i).await?),
    ))
}

async fn get_profile(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<ExportProfile> {
    Ok(axum::Json(store::get_profile(&s.store, &a, id).await?))
}

async fn update_profile(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    Json(patch): Json<UpdateExportProfile>,
) -> Out<ExportProfile> {
    Ok(axum::Json(
        store::update_profile(&s.store, &a, id, patch).await?,
    ))
}

async fn export_run(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    Query(q): Query<ExportQuery>,
) -> ApiResult<Response> {
    let (filename, content_type, bytes) = store::export_run(&s.store, &a, id, q.profile_id).await?;
    let content_type = HeaderValue::from_str(&content_type)
        .map_err(|e| ApiError(hrms_core::Error::internal(e)))?;
    // File names are built from a slug, so they are plain ASCII and need no quoting beyond this.
    let disposition = HeaderValue::from_str(&format!("attachment; filename=\"{filename}\""))
        .map_err(|e| ApiError(hrms_core::Error::internal(e)))?;
    let mut resp = bytes.into_response();
    let headers = resp.headers_mut();
    headers.insert(header::CONTENT_TYPE, content_type);
    headers.insert(header::CONTENT_DISPOSITION, disposition);
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    Ok(resp)
}

async fn worksheet(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> ApiResult<Response> {
    let html = store::worksheet(&s.store, &a, id).await?;
    Ok(([(header::CONTENT_TYPE, "text/html; charset=utf-8")], html).into_response())
}

#[cfg(test)]
mod tests {
    use crate::testing::TestApp;
    use serde_json::json;

    fn profile_body(name: &str) -> serde_json::Value {
        json!({
            "name": name,
            "columns": [
                { "column": "legal_last_name", "header": "Last" },
                { "column": "amount", "header": "Amount" }
            ],
            "granularity": "line_per_earning",
            "earning_codes": { "regular": "Hourly" },
            "include_contractors": false,
            "date_format": "%m/%d/%Y"
        })
    }

    #[tokio::test]
    async fn profile_routes_over_http() {
        let app = TestApp::new().await;
        let (status, body) = app
            .post("/api/v1/export-profiles", profile_body("Payroll"))
            .await;
        assert_eq!(status, 201, "{body}");
        let id = body["id"].as_str().unwrap().to_string();
        assert_eq!(body["granularity"], "line_per_earning");
        assert_eq!(body["earning_codes"]["regular"], "Hourly");

        let (status, body) = app.get(&format!("/api/v1/export-profiles/{id}")).await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["name"], "Payroll");

        let (status, body) = app
            .patch(
                &format!("/api/v1/export-profiles/{id}"),
                json!({ "name": "Payroll v2" }),
            )
            .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["name"], "Payroll v2");

        let (status, body) = app.get("/api/v1/export-profiles").await;
        assert_eq!(status, 200, "{body}");
        let names: Vec<&str> = body
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["Generic CSV", "Patriot pay entry", "Payroll v2"]);
    }

    #[tokio::test]
    async fn builtin_profile_is_read_only_over_http() {
        let app = TestApp::new().await;
        let (status, body) = app
            .get("/api/v1/export-profiles/00000000-0000-0000-0000-000000000000")
            .await;
        assert_eq!(status, 404, "{body}");
        let (status, body) = app
            .patch(
                "/api/v1/export-profiles/04060000-0000-0000-0000-000000000002",
                json!({ "name": "Mine" }),
            )
            .await;
        assert_eq!(status, 409, "{body}");
        let (status, body) = app
            .get("/api/v1/export-profiles/04060000-0000-0000-0000-000000000002")
            .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["builtin"], true);
    }

    #[tokio::test]
    async fn invalid_profile_is_unprocessable() {
        let app = TestApp::new().await;
        let mut bad = profile_body("Bad");
        bad["date_format"] = json!("%Q");
        let (status, body) = app.post("/api/v1/export-profiles", bad).await;
        assert_eq!(status, 422, "{body}");
    }

    #[tokio::test]
    async fn export_and_worksheet_need_a_known_run_and_profile() {
        let app = TestApp::new().await;
        let run = "00000000-0000-0000-0000-0000000000aa";
        let (status, body) = app
            .get(&format!(
                "/api/v1/pay-runs/{run}/export?profile_id=04060000-0000-0000-0000-000000000001"
            ))
            .await;
        assert_eq!(status, 404, "{body}");
        let (status, body) = app.get(&format!("/api/v1/pay-runs/{run}/worksheet")).await;
        assert_eq!(status, 404, "{body}");
    }

    #[tokio::test]
    async fn profiles_are_forbidden_without_pay_manage() {
        let app = TestApp::new().await;
        let token = app.token_for(&["manager"]).await;
        let (status, body) = app.get_as("/api/v1/export-profiles", &token).await;
        assert_eq!(status, 403, "{body}");
        let (status, body) = app
            .post_as("/api/v1/export-profiles", &token, profile_body("Nope"))
            .await;
        assert_eq!(status, 403, "{body}");
    }
}
