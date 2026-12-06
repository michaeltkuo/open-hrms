//! WP-207: bulk worker import from CSV and saved import profiles (PPL-7).
//! `POST /imports/workers` returns 200 with a per-row report, also for dry runs.
use axum::Router;
use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use hrms_store::imports as store;
use hrms_store::imports::{
    ImportReport, ImportRequest, NewImportProfile, ProfileInfo, SavedProfile,
};
use uuid::Uuid;

use crate::AppState;
use crate::error::ApiResult;
use crate::extract::{Auth, Json};

type Out<T> = ApiResult<axum::Json<T>>;
type Created<T> = ApiResult<(StatusCode, axum::Json<T>)>;

/// Largest accepted body for an import. The CSV travels inside the JSON body.
const IMPORT_BODY_LIMIT: usize = 5 * 1024 * 1024;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/imports/workers",
            post(import_workers).layer(DefaultBodyLimit::max(IMPORT_BODY_LIMIT)),
        )
        .route("/import-profiles", get(list_profiles).post(create_profile))
        .route("/import-profiles/{id}", get(get_profile))
}

async fn import_workers(
    State(s): State<AppState>,
    Auth(a): Auth,
    Json(req): Json<ImportRequest>,
) -> Out<ImportReport> {
    Ok(axum::Json(store::import_workers(&s.store, &a, req).await?))
}

async fn list_profiles(State(s): State<AppState>, Auth(a): Auth) -> Out<Vec<ProfileInfo>> {
    Ok(axum::Json(store::list_profiles(&s.store, &a).await?))
}

async fn create_profile(
    State(s): State<AppState>,
    Auth(a): Auth,
    Json(i): Json<NewImportProfile>,
) -> Created<SavedProfile> {
    Ok((
        StatusCode::CREATED,
        axum::Json(store::save_profile(&s.store, &a, i).await?),
    ))
}

async fn get_profile(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<SavedProfile> {
    Ok(axum::Json(store::get_profile(&s.store, &a, id).await?))
}

#[cfg(test)]
mod tests {
    use crate::testing::TestApp;
    use serde_json::json;

    const CSV: &str = "legal_first_name,legal_last_name,email,worker_type,flsa_status\n\
                       Ana,Lopez,ana@example.com,employee,exempt\n";

    #[tokio::test]
    async fn import_dry_run_then_real_then_duplicate() {
        let app = TestApp::new().await;
        let (status, employer) = app
            .post(
                "/api/v1/legal-employers",
                json!({
                    "name": "Studio LLC",
                    "address": { "line1": "1 Main St", "city": "Orlando", "state": "FL", "postal_code": "32801" }
                }),
            )
            .await;
        assert_eq!(status, 201, "{employer}");
        let employer_id = employer["id"].as_str().unwrap();
        let body = |dry_run: bool| {
            json!({
                "profile": "open_hrms",
                "csv": CSV,
                "legal_employer_id": employer_id,
                "default_worker_type": "employee",
                "dry_run": dry_run,
            })
        };

        let (status, report) = app.post("/api/v1/imports/workers", body(true)).await;
        assert_eq!(status, 200, "{report}");
        assert_eq!(report["dry_run"], true);
        assert_eq!(report["rows"][0]["status"], "would_create");
        let (_, workers) = app.get("/api/v1/workers").await;
        assert_eq!(workers.as_array().unwrap().len(), 0);

        let (status, report) = app.post("/api/v1/imports/workers", body(false)).await;
        assert_eq!(status, 200, "{report}");
        assert_eq!(report["created"], 1);
        assert_eq!(report["rows"][0]["status"], "created");
        assert!(report["rows"][0]["worker_id"].is_string());

        let (status, report) = app.post("/api/v1/imports/workers", body(false)).await;
        assert_eq!(status, 200, "{report}");
        assert_eq!(report["duplicates"], 1);
        assert_eq!(report["created"], 0);

        let (status, body) = app
            .post(
                "/api/v1/imports/workers",
                json!({ "profile": "open_hrms", "csv": CSV, "legal_employer_id": employer_id,
                        "default_worker_type": "employee", "unknown": true }),
            )
            .await;
        assert_eq!(status, 422, "{body}");

        let (status, body) = app
            .post(
                "/api/v1/imports/workers",
                json!({ "profile": "nope", "csv": CSV, "legal_employer_id": employer_id,
                        "default_worker_type": "employee" }),
            )
            .await;
        assert_eq!(status, 422);
        assert_eq!(body["error"]["fields"][0]["field"], "profile");
    }

    #[tokio::test]
    async fn import_profile_crud() {
        let app = TestApp::new().await;
        let (status, listed) = app.get("/api/v1/import-profiles").await;
        assert_eq!(status, 200);
        assert_eq!(listed.as_array().unwrap().len(), 2);

        let (status, created) = app
            .post(
                "/api/v1/import-profiles",
                json!({
                    "name": "Acme",
                    "mapping": { "legal_first_name": "First", "legal_last_name": "Last" },
                    "date_format": "%d.%m.%Y"
                }),
            )
            .await;
        assert_eq!(status, 201, "{created}");
        let id = created["id"].as_str().unwrap().to_string();

        let (status, got) = app.get(&format!("/api/v1/import-profiles/{id}")).await;
        assert_eq!(status, 200);
        assert_eq!(got["name"], "Acme");
        assert_eq!(got["mapping"]["legal_last_name"], "Last");

        let (status, listed) = app.get("/api/v1/import-profiles").await;
        assert_eq!(status, 200);
        assert_eq!(listed.as_array().unwrap().len(), 3);

        let (status, _) = app
            .post(
                "/api/v1/import-profiles",
                json!({ "name": "Acme", "mapping": { "legal_first_name": "First", "legal_last_name": "Last" } }),
            )
            .await;
        assert_eq!(status, 409);

        let (status, _) = app
            .get("/api/v1/import-profiles/0190f5a0-0000-7000-8000-000000000000")
            .await;
        assert_eq!(status, 404);
    }
}
