//! Pay runs (WP-404). Thin handlers over `hrms_store::pay_runs`.
use axum::Router;
use axum::http::StatusCode;
use axum::routing::{get, post};
use hrms_core::pay_runs::*;
use hrms_store::pay_runs as store;
use uuid::Uuid;

use crate::AppState;
use crate::error::ApiResult;
use crate::extract::{Auth, Json, Path, Query};

type Out<T> = ApiResult<axum::Json<T>>;
type Created<T> = ApiResult<(StatusCode, axum::Json<T>)>;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/pay-runs", get(list_runs).post(create_run))
        .route("/pay-runs/{id}", get(get_run))
        .route("/pay-runs/{id}/build", post(build_run))
        .route("/pay-runs/{id}/lock", post(lock_run))
        .route("/pay-runs/{id}/workers/{worker_id}", get(worker_detail))
        .route("/me/pay", get(my_pay))
}

async fn list_runs(
    axum::extract::State(s): axum::extract::State<AppState>,
    Auth(a): Auth,
    Query(f): Query<PayRunFilter>,
) -> Out<Vec<PayRun>> {
    Ok(axum::Json(store::list(&s.store, &a, f).await?))
}

async fn create_run(
    axum::extract::State(s): axum::extract::State<AppState>,
    Auth(a): Auth,
    Json(i): Json<NewPayRun>,
) -> Created<PayRun> {
    Ok((
        StatusCode::CREATED,
        axum::Json(store::create(&s.store, &a, i).await?),
    ))
}

async fn get_run(
    axum::extract::State(s): axum::extract::State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<PayRunDetail> {
    Ok(axum::Json(store::get(&s.store, &a, id).await?))
}

async fn build_run(
    axum::extract::State(s): axum::extract::State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<PayRunDetail> {
    Ok(axum::Json(store::build(&s.store, &a, id).await?))
}

async fn lock_run(
    axum::extract::State(s): axum::extract::State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<PayRun> {
    Ok(axum::Json(store::lock(&s.store, &a, id).await?))
}

async fn worker_detail(
    axum::extract::State(s): axum::extract::State<AppState>,
    Auth(a): Auth,
    Path((id, worker_id)): Path<(Uuid, Uuid)>,
) -> Out<WorkerDetail> {
    Ok(axum::Json(
        store::worker_detail(&s.store, &a, id, worker_id).await?,
    ))
}

async fn my_pay(
    axum::extract::State(s): axum::extract::State<AppState>,
    Auth(a): Auth,
) -> Out<Vec<MyPayRun>> {
    Ok(axum::Json(store::me_pay(&s.store, &a).await?))
}

#[cfg(test)]
mod tests {
    use crate::testing::TestApp;
    use serde_json::json;

    #[tokio::test]
    async fn pay_run_routes_over_http() {
        let app = TestApp::new().await;
        let (status, body) = app
            .post(
                "/api/v1/legal-employers",
                json!({
                    "name": "Studio LLC", "ein": "12-3456789",
                    "address": { "line1": "1 Main St", "city": "Orlando", "state": "FL", "postal_code": "32801" }
                }),
            )
            .await;
        assert_eq!(status, 201, "{body}");
        let employer_id = body["id"].as_str().unwrap().to_string();

        let (status, body) = app
            .post(
                "/api/v1/pay-schedules",
                json!({
                    "legal_employer_id": employer_id, "name": "Biweekly", "frequency": "biweekly",
                    "anchor_start": "2026-01-04", "pay_day_offset_days": 5
                }),
            )
            .await;
        assert_eq!(status, 201, "{body}");
        let schedule_id = body["id"].as_str().unwrap().to_string();

        let (status, body) = app
            .post(
                &format!("/api/v1/pay-schedules/{schedule_id}/periods"),
                json!({ "through": "2027-06-30" }),
            )
            .await;
        assert_eq!(status, 200, "{body}");
        let period_id = body[0]["id"].as_str().unwrap().to_string();

        let (status, body) = app
            .post("/api/v1/pay-runs", json!({ "pay_period_id": period_id }))
            .await;
        assert_eq!(status, 201, "{body}");
        assert_eq!(body["status"], "draft");
        assert_eq!(body["legal_employer_id"], employer_id);
        let run_id = body["id"].as_str().unwrap().to_string();

        let (status, body) = app
            .post("/api/v1/pay-runs", json!({ "pay_period_id": period_id }))
            .await;
        assert_eq!(status, 409, "{body}");

        let (status, body) = app.get("/api/v1/pay-runs").await;
        assert_eq!(status, 200);
        assert_eq!(body.as_array().unwrap().len(), 1);
        let (status, body) = app.get("/api/v1/pay-runs?status=locked").await;
        assert_eq!(status, 200);
        assert!(body.as_array().unwrap().is_empty());

        let (status, body) = app.get(&format!("/api/v1/pay-runs/{run_id}")).await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["worker_count"], 0);
        assert!(body["workers"].as_array().unwrap().is_empty());

        let (status, body) = app
            .post(&format!("/api/v1/pay-runs/{run_id}/build"), json!({}))
            .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["status"], "review");

        // Lock works on a run in review; with nobody to pay it locks cleanly.
        let (status, body) = app
            .post(&format!("/api/v1/pay-runs/{run_id}/lock"), json!({}))
            .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["status"], "locked");

        let (status, body) = app
            .post(&format!("/api/v1/pay-runs/{run_id}/build"), json!({}))
            .await;
        assert_eq!(status, 409, "{body}");
    }

    #[tokio::test]
    async fn pay_run_writes_need_pay_manage_and_bad_input_is_422() {
        let app = TestApp::new().await;
        let hr = app.token_for(&["hr_admin"]).await;
        let (status, _) = app
            .post_as(
                "/api/v1/pay-runs",
                &hr,
                json!({ "pay_period_id": uuid::Uuid::now_v7().to_string() }),
            )
            .await;
        assert_eq!(status, 403);

        let (status, body) = app
            .post(
                "/api/v1/pay-runs",
                json!({ "pay_period_id": uuid::Uuid::now_v7().to_string(), "bogus": 1 }),
            )
            .await;
        assert_eq!(status, 422, "{body}");

        let (status, _) = app.get("/api/v1/pay-runs/not-a-uuid").await;
        assert_eq!(status, 422);

        let (status, _) = app.get("/api/v1/pay-runs?status=voided").await;
        assert_eq!(status, 422);

        let (status, body) = app.get("/api/v1/me/pay").await;
        assert_eq!(status, 200, "{body}");
        assert!(body.as_array().unwrap().is_empty());
    }
}
