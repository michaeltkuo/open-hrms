//! Pay schedules and pay periods (WP-301). Thin handlers over `hrms_store::pay_periods`.
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::get;
use chrono::NaiveDate;
use hrms_core::pay_periods::*;
use hrms_store::pay_periods as store;
use serde::Deserialize;
use uuid::Uuid;

use crate::AppState;
use crate::error::ApiResult;
use crate::extract::{Auth, Json};

type Out<T> = ApiResult<axum::Json<T>>;
type Created<T> = ApiResult<(StatusCode, axum::Json<T>)>;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/pay-schedules", get(list_schedules).post(create_schedule))
        .route(
            "/pay-schedules/{id}",
            get(get_schedule).patch(update_schedule),
        )
        .route(
            "/pay-schedules/{id}/periods",
            get(list_periods).post(ensure_periods),
        )
        .route("/pay-periods/{id}", get(get_period))
}

#[derive(Deserialize)]
struct PeriodsQuery {
    from: Option<NaiveDate>,
    to: Option<NaiveDate>,
}

#[derive(Deserialize)]
struct ThroughBody {
    through: NaiveDate,
}

async fn list_schedules(State(s): State<AppState>, Auth(a): Auth) -> Out<Vec<PaySchedule>> {
    Ok(axum::Json(store::list_pay_schedules(&s.store, &a).await?))
}

async fn create_schedule(
    State(s): State<AppState>,
    Auth(a): Auth,
    Json(i): Json<NewPaySchedule>,
) -> Created<PaySchedule> {
    Ok((
        StatusCode::CREATED,
        axum::Json(store::create_pay_schedule(&s.store, &a, i).await?),
    ))
}

async fn get_schedule(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<PaySchedule> {
    Ok(axum::Json(store::get_pay_schedule(&s.store, &a, id).await?))
}

async fn update_schedule(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    Json(i): Json<UpdatePaySchedule>,
) -> Out<PaySchedule> {
    Ok(axum::Json(
        store::update_pay_schedule(&s.store, &a, id, i).await?,
    ))
}

/// Creates the missing periods through `through` (idempotent) and returns the schedule's periods in range.
async fn ensure_periods(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    Json(body): Json<ThroughBody>,
) -> Out<Vec<PayPeriod>> {
    Ok(axum::Json(
        store::ensure_periods(&s.store, &a, id, body.through).await?,
    ))
}

async fn list_periods(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    Query(q): Query<PeriodsQuery>,
) -> Out<Vec<PayPeriod>> {
    let from = q.from.ok_or(hrms_core::Error::Validation(vec![
        hrms_core::FieldError::new("from", "is required"),
    ]))?;
    let to = q.to.ok_or(hrms_core::Error::Validation(vec![
        hrms_core::FieldError::new("to", "is required"),
    ]))?;
    Ok(axum::Json(
        store::list_periods(&s.store, &a, id, from, to).await?,
    ))
}

async fn get_period(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<PayPeriod> {
    Ok(axum::Json(store::get_pay_period(&s.store, &a, id).await?))
}

#[cfg(test)]
mod tests {
    use crate::testing::TestApp;
    use serde_json::json;

    async fn employer(app: &TestApp) -> String {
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
        body["id"].as_str().unwrap().to_string()
    }

    #[tokio::test]
    async fn pay_schedule_routes_over_http() {
        let app = TestApp::new().await;
        let employer_id = employer(&app).await;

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
        let id = body["id"].as_str().unwrap().to_string();

        let (status, body) = app.get("/api/v1/pay-schedules").await;
        assert_eq!(status, 200);
        assert_eq!(body.as_array().unwrap().len(), 1);

        let (status, body) = app.get(&format!("/api/v1/pay-schedules/{id}")).await;
        assert_eq!(status, 200);
        assert_eq!(body["frequency"], "biweekly");

        let (status, body) = app
            .patch(
                &format!("/api/v1/pay-schedules/{id}"),
                json!({ "name": "Crew" }),
            )
            .await;
        assert_eq!(status, 200);
        assert_eq!(body["name"], "Crew");

        let (status, body) = app
            .post(
                &format!("/api/v1/pay-schedules/{id}/periods"),
                json!({ "through": "2027-06-30" }),
            )
            .await;
        assert_eq!(status, 200, "{body}");
        let periods = body.as_array().unwrap();
        assert!(!periods.is_empty());
        let period_id = periods[0]["id"].as_str().unwrap().to_string();
        let first_start = periods[0]["start_date"].as_str().unwrap().to_string();
        let last_end = periods[periods.len() - 1]["end_date"]
            .as_str()
            .unwrap()
            .to_string();

        let (status, body) = app
            .get(&format!(
                "/api/v1/pay-schedules/{id}/periods?from={first_start}&to={last_end}"
            ))
            .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body.as_array().unwrap().len(), periods.len());

        let (status, body) = app.get(&format!("/api/v1/pay-periods/{period_id}")).await;
        assert_eq!(status, 200);
        assert_eq!(body["status"], "open");
    }

    #[tokio::test]
    async fn errors_have_standard_shape() {
        let app = TestApp::new().await;
        let employer_id = employer(&app).await;

        let (status, body) = app
            .post(
                "/api/v1/pay-schedules",
                json!({
                    "legal_employer_id": employer_id, "name": "", "frequency": "weekly",
                    "anchor_start": "2026-01-04", "pay_day_offset_days": 40
                }),
            )
            .await;
        assert_eq!(status, 422);
        assert_eq!(body["error"]["code"], "validation");
        assert_eq!(body["error"]["fields"][0]["field"], "name");

        let (status, body) = app
            .get("/api/v1/pay-schedules/00000000-0000-0000-0000-000000000000/periods")
            .await;
        assert_eq!(status, 422, "{body}");

        let (status, _) = app.get_as("/api/v1/pay-schedules", "hrms_bad").await;
        assert_eq!(status, 401);
    }
}
