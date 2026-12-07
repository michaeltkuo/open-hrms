//! Time-off routes (WP-401): types, policies, holidays, balances, the ledger and adjustments.
//! Thin handlers over `hrms_store::time_off`. Bad query strings use the standard error shape.
use axum::Router;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::get;
use chrono::{NaiveDate, Utc};
use hrms_core::time_off::*;
use hrms_core::{Error, FieldError};
use hrms_store::time_off as store;
use serde::Deserialize;
use uuid::Uuid;

use crate::AppState;
use crate::error::{ApiError, ApiResult};
use crate::extract::{Auth, Json};

type Out<T> = ApiResult<axum::Json<T>>;
type Created<T> = ApiResult<(StatusCode, axum::Json<T>)>;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/time-off/types", get(list_types).post(create_type))
        .route("/time-off/types/{id}", axum::routing::patch(update_type))
        .route("/time-off/policies", get(list_policies).post(create_policy))
        .route(
            "/time-off/policies/{id}",
            axum::routing::patch(update_policy),
        )
        .route("/holidays", get(list_holidays).post(create_holiday))
        .route("/holidays/federal", axum::routing::post(install_federal))
        .route("/workers/{id}/time-off/balances", get(worker_balances))
        .route("/workers/{id}/time-off/ledger", get(worker_ledger))
        .route("/workers/{id}/time-off/adjust", axum::routing::post(adjust))
        .route("/me/time-off/balances", get(my_balances))
}

#[derive(Debug, Deserialize)]
struct OnQuery {
    on: Option<NaiveDate>,
}

#[derive(Debug, Deserialize)]
struct LedgerQuery {
    type_id: Uuid,
}

#[derive(Debug, Deserialize)]
struct HolidayQuery {
    year: Option<i32>,
    legal_employer_id: Option<Uuid>,
}

#[derive(Debug, Deserialize)]
struct FederalBody {
    year: i32,
    #[serde(default)]
    legal_employer_id: Option<Uuid>,
}

fn bad_query(e: QueryRejection) -> ApiError {
    ApiError(Error::Validation(vec![FieldError::new(
        "_query",
        e.body_text(),
    )]))
}

async fn list_types(State(s): State<AppState>, Auth(a): Auth) -> Out<Vec<TimeOffType>> {
    Ok(axum::Json(store::list_time_off_types(&s.store, &a).await?))
}

async fn create_type(
    State(s): State<AppState>,
    Auth(a): Auth,
    Json(i): Json<NewTimeOffType>,
) -> Created<TimeOffType> {
    Ok((
        StatusCode::CREATED,
        axum::Json(store::create_time_off_type(&s.store, &a, i).await?),
    ))
}

async fn update_type(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    Json(i): Json<UpdateTimeOffType>,
) -> Out<TimeOffType> {
    Ok(axum::Json(
        store::update_time_off_type(&s.store, &a, id, i).await?,
    ))
}

async fn list_policies(State(s): State<AppState>, Auth(a): Auth) -> Out<Vec<TimeOffPolicy>> {
    Ok(axum::Json(
        store::list_time_off_policies(&s.store, &a).await?,
    ))
}

async fn create_policy(
    State(s): State<AppState>,
    Auth(a): Auth,
    Json(i): Json<NewTimeOffPolicy>,
) -> Created<TimeOffPolicy> {
    Ok((
        StatusCode::CREATED,
        axum::Json(store::create_time_off_policy(&s.store, &a, i).await?),
    ))
}

async fn update_policy(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    Json(i): Json<UpdateTimeOffPolicy>,
) -> Out<TimeOffPolicy> {
    Ok(axum::Json(
        store::update_time_off_policy(&s.store, &a, id, i).await?,
    ))
}

async fn list_holidays(
    State(s): State<AppState>,
    Auth(a): Auth,
    q: Result<Query<HolidayQuery>, QueryRejection>,
) -> Out<Vec<Holiday>> {
    let Query(f) = q.map_err(bad_query)?;
    Ok(axum::Json(
        store::list_holidays(&s.store, &a, f.year, f.legal_employer_id).await?,
    ))
}

async fn create_holiday(
    State(s): State<AppState>,
    Auth(a): Auth,
    Json(i): Json<NewHoliday>,
) -> Created<Holiday> {
    Ok((
        StatusCode::CREATED,
        axum::Json(store::create_holiday(&s.store, &a, i).await?),
    ))
}

/// Returns the holidays that were added; dates already present are skipped.
async fn install_federal(
    State(s): State<AppState>,
    Auth(a): Auth,
    Json(i): Json<FederalBody>,
) -> Created<Vec<Holiday>> {
    Ok((
        StatusCode::CREATED,
        axum::Json(
            store::install_federal_holidays(&s.store, &a, i.year, i.legal_employer_id).await?,
        ),
    ))
}

/// Balances on `on` (default: today, UTC).
async fn worker_balances(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    q: Result<Query<OnQuery>, QueryRejection>,
) -> Out<Vec<TypeBalance>> {
    let Query(q) = q.map_err(bad_query)?;
    let on = q.on.unwrap_or_else(|| Utc::now().date_naive());
    Ok(axum::Json(store::balances(&s.store, &a, id, on).await?))
}

async fn worker_ledger(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    q: Result<Query<LedgerQuery>, QueryRejection>,
) -> Out<Vec<LedgerEntry>> {
    let Query(q) = q.map_err(bad_query)?;
    Ok(axum::Json(
        store::ledger(&s.store, &a, id, q.type_id).await?,
    ))
}

async fn adjust(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    Json(i): Json<AdjustBalance>,
) -> Created<LedgerEntry> {
    Ok((
        StatusCode::CREATED,
        axum::Json(store::adjust_balance(&s.store, &a, id, i).await?),
    ))
}

/// The signed-in worker's own balances.
async fn my_balances(
    State(s): State<AppState>,
    Auth(a): Auth,
    q: Result<Query<OnQuery>, QueryRejection>,
) -> Out<Vec<TypeBalance>> {
    let Query(q) = q.map_err(bad_query)?;
    let id = a.worker_id.ok_or(Error::NotFound("worker"))?;
    let on = q.on.unwrap_or_else(|| Utc::now().date_naive());
    Ok(axum::Json(store::balances(&s.store, &a, id, on).await?))
}

#[cfg(test)]
mod tests {
    use crate::testing::TestApp;
    use serde_json::{Value, json};

    fn vac_body() -> Value {
        json!({ "name": "Vacation", "code": "VAC" })
    }

    async fn vacation(app: &TestApp) -> String {
        let (s, b) = app.post("/api/v1/time-off/types", vac_body()).await;
        assert_eq!(s, 201, "{b}");
        b["id"].as_str().unwrap().to_string()
    }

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
        let (s, w) = app
            .post(
                "/api/v1/workers",
                json!({
                    "legal_first_name": "Ada", "legal_last_name": "Lovelace",
                    "email": "ada@example.com", "worker_type": "employee",
                    "legal_employer_id": e["id"], "flsa_status": "non_exempt"
                }),
            )
            .await;
        assert_eq!(s, 201, "{w}");
        w["id"].as_str().unwrap().to_string()
    }

    #[tokio::test]
    async fn types_create_list_update() {
        let app = TestApp::new().await;
        let id = vacation(&app).await;
        let (s, body) = app
            .patch(
                &format!("/api/v1/time-off/types/{id}"),
                json!({ "name": "Paid vacation", "tracks_balance": true }),
            )
            .await;
        assert_eq!(s, 200, "{body}");
        assert_eq!(body["name"], "Paid vacation");
        let (s, body) = app.get("/api/v1/time-off/types").await;
        assert_eq!(s, 200);
        assert_eq!(body.as_array().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn type_validation_is_422_and_duplicate_is_409() {
        let app = TestApp::new().await;
        let (s, body) = app
            .post("/api/v1/time-off/types", json!({ "name": "", "code": "x" }))
            .await;
        assert_eq!(s, 422);
        assert_eq!(body["error"]["code"], "validation");
        vacation(&app).await;
        let (s, _) = app.post("/api/v1/time-off/types", vac_body()).await;
        assert_eq!(s, 409);
    }

    #[tokio::test]
    async fn manager_cannot_configure_but_can_read() {
        let app = TestApp::new().await;
        vacation(&app).await;
        let manager = app.token_for(&["manager"]).await;
        let (s, _) = app
            .post_as("/api/v1/time-off/types", &manager, vac_body())
            .await;
        assert_eq!(s, 403);
        let (s, body) = app.get_as("/api/v1/time-off/types", &manager).await;
        assert_eq!(s, 200, "{body}");
    }

    #[tokio::test]
    async fn policy_needs_a_real_type() {
        let app = TestApp::new().await;
        let (s, body) = app
            .post(
                "/api/v1/time-off/policies",
                json!({
                    "type_id": "00000000-0000-0000-0000-000000000000",
                    "name": "Accrual",
                    "worker_types": ["employee"],
                    "accrual": { "method": "per_hour_worked", "minutes_per_hour_worked": 2 }
                }),
            )
            .await;
        assert_eq!(s, 422, "{body}");
        assert_eq!(body["error"]["fields"][0]["field"], "type_id");

        let type_id = vacation(&app).await;
        let (s, body) = app
            .post(
                "/api/v1/time-off/policies",
                json!({
                    "type_id": type_id,
                    "name": "Accrual",
                    "worker_types": ["employee"],
                    "accrual": { "method": "per_hour_worked", "minutes_per_hour_worked": 2 },
                    "cap_minutes": 4800
                }),
            )
            .await;
        assert_eq!(s, 201, "{body}");
        assert_eq!(body["accrual"]["method"], "per_hour_worked");
        let id = body["id"].as_str().unwrap().to_string();
        let (s, body) = app
            .patch(
                &format!("/api/v1/time-off/policies/{id}"),
                json!({ "cap_minutes": null }),
            )
            .await;
        assert_eq!(s, 200, "{body}");
        assert!(body["cap_minutes"].is_null());
    }

    #[tokio::test]
    async fn federal_holidays_install_once() {
        let app = TestApp::new().await;
        let (s, body) = app
            .post("/api/v1/holidays/federal", json!({ "year": 2026 }))
            .await;
        assert_eq!(s, 201, "{body}");
        assert_eq!(body.as_array().unwrap().len(), 11);
        let (s, body) = app
            .post("/api/v1/holidays/federal", json!({ "year": 2026 }))
            .await;
        assert_eq!(s, 201);
        assert!(body.as_array().unwrap().is_empty());
        let (s, body) = app.get("/api/v1/holidays?year=2026").await;
        assert_eq!(s, 200);
        assert_eq!(body.as_array().unwrap().len(), 11);
        let (s, _) = app.get("/api/v1/holidays?year=abc").await;
        assert_eq!(s, 422);
    }

    #[tokio::test]
    async fn adjust_then_read_balances_and_ledger() {
        let app = TestApp::new().await;
        let type_id = vacation(&app).await;
        let worker = employee(&app).await;

        let (s, body) = app
            .post(
                &format!("/api/v1/workers/{worker}/time-off/adjust"),
                json!({ "type_id": type_id, "minutes": 600, "note": "Opening balance" }),
            )
            .await;
        assert_eq!(s, 201, "{body}");
        assert_eq!(body["kind"], "adjustment");

        let (s, body) = app
            .post(
                &format!("/api/v1/workers/{worker}/time-off/adjust"),
                json!({ "type_id": type_id, "minutes": 60, "note": " " }),
            )
            .await;
        assert_eq!(s, 422, "{body}");

        let (s, body) = app
            .get(&format!("/api/v1/workers/{worker}/time-off/balances"))
            .await;
        assert_eq!(s, 200, "{body}");
        assert_eq!(body[0]["balance_minutes"], 600);
        assert_eq!(body[0]["type"]["code"], "VAC");

        let (s, body) = app
            .get(&format!(
                "/api/v1/workers/{worker}/time-off/ledger?type_id={type_id}"
            ))
            .await;
        assert_eq!(s, 200);
        assert_eq!(body.as_array().unwrap().len(), 1);

        let (s, _) = app
            .get(&format!("/api/v1/workers/{worker}/time-off/ledger"))
            .await;
        assert_eq!(s, 422, "type_id is required");
    }

    #[tokio::test]
    async fn my_balances_needs_a_linked_worker() {
        let app = TestApp::new().await;
        // The owner token is not linked to a worker record.
        let (s, _) = app.get("/api/v1/me/time-off/balances").await;
        assert_eq!(s, 404);
    }

    #[tokio::test]
    async fn balances_need_approver_or_pay_permission() {
        let app = TestApp::new().await;
        let type_id = vacation(&app).await;
        let worker = employee(&app).await;
        let _ = type_id;
        let employee_token = app.token_for(&["employee"]).await;
        let (s, _) = app
            .get_as(
                &format!("/api/v1/workers/{worker}/time-off/balances"),
                &employee_token,
            )
            .await;
        assert_eq!(s, 403);
    }
}
