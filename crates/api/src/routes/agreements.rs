//! Compensation agreement routes (WP-205). Thin handlers: parse, call the store, shape the response.
use axum::Router;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use chrono::NaiveDate;
use hrms_core::agreements::*;
use hrms_core::{Error, FieldError};
use hrms_store::agreements as store;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::AppState;
use crate::error::{ApiError, ApiResult};
use crate::extract::{Auth, Json};

type Out<T> = ApiResult<axum::Json<T>>;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/workers/{id}/agreements",
            get(list_agreements).post(create_agreement),
        )
        .route("/workers/{id}/agreements/current", get(current_agreement))
        .route("/agreements/check", post(check_agreement))
        .route("/agreements/{id}", get(get_agreement))
}

/// Response of `POST /workers/{id}/agreements`.
#[derive(Serialize)]
struct AgreementCreated {
    agreement: Agreement,
    warnings: Vec<Warning>,
}

#[derive(Deserialize)]
struct CurrentQuery {
    date: NaiveDate,
}

async fn list_agreements(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(worker_id): Path<Uuid>,
) -> Out<Vec<Agreement>> {
    Ok(axum::Json(
        store::list_agreements(&s.store, &a, worker_id).await?,
    ))
}

async fn create_agreement(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(worker_id): Path<Uuid>,
    Json(i): Json<NewAgreement>,
) -> ApiResult<(StatusCode, axum::Json<AgreementCreated>)> {
    let (agreement, warnings) = store::create_agreement(&s.store, &a, worker_id, i).await?;
    Ok((
        StatusCode::CREATED,
        axum::Json(AgreementCreated {
            agreement,
            warnings,
        }),
    ))
}

async fn get_agreement(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<Agreement> {
    Ok(axum::Json(store::get_agreement(&s.store, &a, id).await?))
}

/// `GET /workers/{id}/agreements/current?date=YYYY-MM-DD`. 404 when no version applies on that date.
async fn current_agreement(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(worker_id): Path<Uuid>,
    q: Result<Query<CurrentQuery>, QueryRejection>,
) -> Out<Agreement> {
    let Query(q) = q.map_err(|e| {
        ApiError(Error::Validation(vec![FieldError::new(
            "date",
            e.body_text(),
        )]))
    })?;
    store::current_agreement(&s.store, &a, worker_id, q.date)
        .await?
        .map(axum::Json)
        .ok_or(ApiError(Error::NotFound("compensation_agreement")))
}

async fn check_agreement(
    State(s): State<AppState>,
    Auth(a): Auth,
    Json(i): Json<AgreementCheckInput>,
) -> Out<AgreementCheck> {
    Ok(axum::Json(store::check_agreement(&s.store, &a, i).await?))
}

#[cfg(test)]
mod tests {
    use crate::testing::TestApp;
    use serde_json::{Value, json};

    /// Creates an employer, a Florida location and an employee. Returns the worker id.
    async fn employee(app: &TestApp) -> String {
        let (s, e) = app
            .post(
                "/api/v1/legal-employers",
                json!({
                    "name": "Studio LLC",
                    "address": { "line1": "1 Main St", "city": "Orlando", "state": "FL", "postal_code": "32801" }
                }),
            )
            .await;
        assert_eq!(s, 201, "{e}");
        let (s, l) = app
            .post(
                "/api/v1/work-locations",
                json!({
                    "legal_employer_id": e["id"], "name": "HQ", "time_zone": "America/New_York",
                    "address": { "line1": "1 Main St", "city": "Orlando", "state": "FL", "postal_code": "32801" }
                }),
            )
            .await;
        assert_eq!(s, 201, "{l}");
        let (s, w) = app
            .post(
                "/api/v1/workers",
                json!({
                    "legal_first_name": "Ada", "legal_last_name": "Lovelace",
                    "worker_type": "employee", "legal_employer_id": e["id"],
                    "home_location_id": l["id"], "flsa_status": "non_exempt"
                }),
            )
            .await;
        assert_eq!(s, 201, "{w}");
        w["id"].as_str().unwrap().to_string()
    }

    #[tokio::test]
    async fn create_list_get_and_current_over_http() {
        let app = TestApp::new().await;
        let worker = employee(&app).await;
        let path = format!("/api/v1/workers/{worker}/agreements");

        let (status, body) = app
            .post(
                &path,
                json!({ "effective_date": "2026-01-01", "lines": [
                { "basis": "hourly", "amount": 700 }
            ] }),
            )
            .await;
        assert_eq!(status, 201, "{body}");
        assert_eq!(body["agreement"]["version"], 1);
        assert_eq!(body["warnings"][0]["kind"], "below_minimum_wage");
        let id1 = body["agreement"]["id"].as_str().unwrap().to_string();

        let (status, body) = app
            .post(
                &path,
                json!({ "effective_date": "2026-06-01", "lines": [
                { "basis": "hourly", "amount": 2500, "description": "Lead" }
            ] }),
            )
            .await;
        assert_eq!(status, 201, "{body}");
        assert_eq!(body["agreement"]["version"], 2);
        assert_eq!(body["warnings"], json!([]));

        let (status, body) = app.get(&path).await;
        assert_eq!(status, 200);
        assert_eq!(body[0]["version"], 2);
        assert_eq!(body[1]["version"], 1);

        let (status, body) = app.get(&format!("/api/v1/agreements/{id1}")).await;
        assert_eq!(status, 200);
        assert_eq!(body["lines"][0]["amount"], 700);

        let (status, body) = app.get(&format!("{path}/current?date=2026-03-01")).await;
        assert_eq!(status, 200);
        assert_eq!(body["version"], 1);
        let (status, body) = app.get(&format!("{path}/current?date=2026-07-01")).await;
        assert_eq!(status, 200);
        assert_eq!(body["version"], 2);
        let (status, _) = app.get(&format!("{path}/current?date=2025-01-01")).await;
        assert_eq!(status, 404);
        let (status, body) = app.get(&format!("{path}/current")).await;
        assert_eq!(status, 422, "{body}");
        assert_eq!(body["error"]["fields"][0]["field"], "date");
    }

    #[tokio::test]
    async fn unknown_fields_and_bad_lines_are_422() {
        let app = TestApp::new().await;
        let worker = employee(&app).await;
        let path = format!("/api/v1/workers/{worker}/agreements");
        let (status, body) = app
            .post(
                &path,
                json!({ "effective_date": "2026-01-01", "lines": [
                { "basis": "per_unit", "amount": 500 }
            ] }),
            )
            .await;
        assert_eq!(status, 422);
        assert_eq!(body["error"]["code"], "validation");
        assert_eq!(body["error"]["fields"][0]["field"], "lines[0].unit_label");

        let (status, _) = app
            .post(
                &path,
                json!({ "effective_date": "2026-01-01", "lines": [], "bogus": 1 }),
            )
            .await;
        assert_eq!(status, 422);

        let (status, _) = app
            .post(
                &format!("/api/v1/workers/{}/agreements", hrms_core::ids::new_id()),
                json!({
                    "effective_date": "2026-01-01", "lines": [{ "basis": "hourly", "amount": 2000 }]
                }),
            )
            .await;
        assert_eq!(status, 404);
    }

    #[tokio::test]
    async fn employees_read_only_their_own_agreement() {
        let app = TestApp::new().await;
        let worker = employee(&app).await;
        let (status, body) = app
            .post(
                &format!("/api/v1/workers/{worker}/agreements"),
                json!({ "effective_date": "2026-01-01", "lines": [{ "basis": "hourly", "amount": 2000 }] }),
            )
            .await;
        assert_eq!(status, 201, "{body}");
        let id = body["agreement"]["id"].as_str().unwrap().to_string();

        let token = app.token_for(&["employee"]).await;
        let (status, _) = app
            .request(
                axum::http::Method::POST,
                &format!("/api/v1/workers/{worker}/agreements"),
                &token,
                Some(json!({ "effective_date": "2026-01-01", "lines": [] })),
            )
            .await;
        assert_eq!(status, 403);
        let (status, _) = app
            .get_as(&format!("/api/v1/agreements/{id}"), &token)
            .await;
        assert_eq!(status, 403);
    }

    #[tokio::test]
    async fn check_returns_errors_and_warnings_without_saving() {
        let app = TestApp::new().await;
        let (status, body): (u16, Value) = app
            .post(
                "/api/v1/agreements/check",
                json!({
                    "worker_type": "contractor", "flsa_status": null, "state": "FL", "date": "2026-01-01",
                    "lines": [{ "basis": "salary", "amount": 6000000 }]
                }),
            )
            .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["errors"], json!([]));
        assert_eq!(body["warnings"][0]["kind"], "employee_basis_for_contractor");

        let (status, body) = app
            .post(
                "/api/v1/agreements/check",
                json!({
                    "worker_type": "employee", "flsa_status": "exempt", "state": "ZZ", "date": "2026-01-01",
                    "lines": [{ "basis": "commission", "amount": 0 }]
                }),
            )
            .await;
        assert_eq!(status, 200, "{body}");
        let fields: Vec<&str> = body["errors"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["field"].as_str().unwrap())
            .collect();
        assert_eq!(
            fields,
            [
                "lines[0].commission_bps",
                "lines[0].commission_base",
                "state"
            ]
        );

        let token = app.token_for(&["employee"]).await;
        let (status, _) = app
            .post_as(
                "/api/v1/agreements/check",
                &token,
                json!({ "worker_type": "employee", "state": "FL", "date": "2026-01-01", "lines": [] }),
            )
            .await;
        assert_eq!(status, 403);
    }
}
