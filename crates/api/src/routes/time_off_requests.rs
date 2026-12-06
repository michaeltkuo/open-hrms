//! Time-off request routes (WP-402): requests, approvals, the team calendar and the worker's own
//! requests. Thin handlers over `hrms_store::time_off_requests`.
use axum::Router;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use chrono::NaiveDate;
use hrms_core::Error;
use hrms_core::time_off_requests::*;
use hrms_store::time_off_requests as store;
use serde::Deserialize;
use uuid::Uuid;

use crate::AppState;
use crate::error::ApiResult;
use crate::extract::{Auth, Json, Path, Query};

type Out<T> = ApiResult<axum::Json<T>>;
type Created<T> = ApiResult<(StatusCode, axum::Json<T>)>;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/time-off/requests", get(list).post(create))
        .route("/time-off/requests/{id}", get(get_one))
        .route("/time-off/requests/{id}/approve", post(approve))
        .route("/time-off/requests/{id}/deny", post(deny))
        .route("/time-off/requests/{id}/cancel", post(cancel))
        .route("/time-off/calendar", get(calendar))
        .route("/me/time-off/requests", get(my_list).post(my_create))
}

#[derive(Debug, Deserialize)]
struct ListQuery {
    worker_id: Option<Uuid>,
    status: Option<RequestStatus>,
}

#[derive(Debug, Deserialize)]
struct StatusQuery {
    status: Option<RequestStatus>,
}

#[derive(Debug, Deserialize)]
struct CalendarQuery {
    from: NaiveDate,
    to: NaiveDate,
    location_id: Option<Uuid>,
}

/// Body of `POST /me/time-off/requests`: the worker is the signed-in account's own worker.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct MyRequestBody {
    type_id: Uuid,
    days: Vec<DayPart>,
    #[serde(default)]
    note: Option<String>,
}

async fn list(
    State(s): State<AppState>,
    Auth(a): Auth,
    Query(q): Query<ListQuery>,
) -> Out<Vec<TimeOffRequest>> {
    Ok(axum::Json(
        store::list_time_off_requests(&s.store, &a, q.worker_id, q.status).await?,
    ))
}

async fn create(
    State(s): State<AppState>,
    Auth(a): Auth,
    Json(i): Json<NewTimeOffRequest>,
) -> Created<CreatedTimeOffRequest> {
    Ok((
        StatusCode::CREATED,
        axum::Json(store::create_time_off_request(&s.store, &a, i).await?),
    ))
}

async fn get_one(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<TimeOffRequest> {
    Ok(axum::Json(
        store::get_time_off_request(&s.store, &a, id).await?,
    ))
}

async fn approve(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    Json(i): Json<ApproveTimeOffRequest>,
) -> Out<TimeOffRequest> {
    Ok(axum::Json(
        store::approve_time_off_request(&s.store, &a, id, i).await?,
    ))
}

async fn deny(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    Json(i): Json<DenyTimeOffRequest>,
) -> Out<TimeOffRequest> {
    Ok(axum::Json(
        store::deny_time_off_request(&s.store, &a, id, i).await?,
    ))
}

async fn cancel(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<TimeOffRequest> {
    Ok(axum::Json(
        store::cancel_time_off_request(&s.store, &a, id).await?,
    ))
}

async fn calendar(
    State(s): State<AppState>,
    Auth(a): Auth,
    Query(q): Query<CalendarQuery>,
) -> Out<Vec<TimeOffRequest>> {
    Ok(axum::Json(
        store::calendar(&s.store, &a, q.from, q.to, q.location_id).await?,
    ))
}

/// The signed-in account's own requests. An account with no linked worker has none.
async fn my_list(
    State(s): State<AppState>,
    Auth(a): Auth,
    Query(q): Query<StatusQuery>,
) -> Out<Vec<TimeOffRequest>> {
    let Some(worker_id) = a.worker_id else {
        return Ok(axum::Json(Vec::new()));
    };
    Ok(axum::Json(
        store::list_time_off_requests(&s.store, &a, Some(worker_id), q.status).await?,
    ))
}

async fn my_create(
    State(s): State<AppState>,
    Auth(a): Auth,
    Json(b): Json<MyRequestBody>,
) -> Created<CreatedTimeOffRequest> {
    let worker_id = a
        .worker_id
        .ok_or_else(|| Error::Forbidden("no worker record is linked to this account".into()))?;
    let input = NewTimeOffRequest {
        worker_id,
        type_id: b.type_id,
        days: b.days,
        note: b.note,
    };
    Ok((
        StatusCode::CREATED,
        axum::Json(store::create_time_off_request(&s.store, &a, input).await?),
    ))
}

#[cfg(test)]
mod tests {
    use crate::testing::TestApp;
    use serde_json::{Value, json};

    /// An employee with a legal employer, a home location, a vacation type and a starting balance
    /// of 960 minutes. Returns (worker id, type id).
    async fn setup(app: &TestApp) -> (String, String) {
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
        let worker = w["id"].as_str().unwrap().to_string();
        let (s, t) = app
            .post(
                "/api/v1/time-off/types",
                json!({ "name": "Vacation", "code": "VAC" }),
            )
            .await;
        assert_eq!(s, 201, "{t}");
        let ty = t["id"].as_str().unwrap().to_string();
        let (s, b) = app
            .post(
                &format!("/api/v1/workers/{worker}/time-off/adjust"),
                json!({ "type_id": ty, "minutes": 960, "note": "Starting balance" }),
            )
            .await;
        assert_eq!(s, 201, "{b}");
        (worker, ty)
    }

    /// Balance of the vacation type on 2030-12-31.
    async fn balance(app: &TestApp, worker: &str) -> i64 {
        let (s, b) = app
            .get(&format!(
                "/api/v1/workers/{worker}/time-off/balances?on=2030-12-31"
            ))
            .await;
        assert_eq!(s, 200, "{b}");
        b[0]["balance_minutes"].as_i64().unwrap()
    }

    fn day(date: &str, minutes: i64) -> Value {
        json!({ "date": date, "minutes": minutes })
    }

    #[tokio::test]
    async fn create_approve_and_cancel_round_trip() {
        let app = TestApp::new().await;
        let (worker, ty) = setup(&app).await;
        let (s, body) = app
            .post(
                "/api/v1/time-off/requests",
                json!({
                    "worker_id": worker, "type_id": ty,
                    "days": [day("2030-07-01", 480), day("2030-07-02", 480)],
                    "note": "Trip"
                }),
            )
            .await;
        assert_eq!(s, 201, "{body}");
        assert_eq!(body["status"], "pending");
        assert_eq!(body["total_minutes"], 960);
        assert_eq!(body["start_date"], "2030-07-01");
        assert_eq!(body["end_date"], "2030-07-02");
        assert_eq!(body["skipped_holidays"], json!([]));
        let id = body["id"].as_str().unwrap().to_string();

        let (s, got) = app.get(&format!("/api/v1/time-off/requests/{id}")).await;
        assert_eq!(s, 200, "{got}");
        assert_eq!(got["days"][0]["minutes"], 480);

        let (s, ap) = app
            .post(
                &format!("/api/v1/time-off/requests/{id}/approve"),
                json!({ "note": "Enjoy" }),
            )
            .await;
        assert_eq!(s, 200, "{ap}");
        assert_eq!(ap["status"], "approved");
        assert_eq!(ap["decision_note"], "Enjoy");
        assert_eq!(balance(&app, &worker).await, 0);

        let (s, again) = app
            .post(
                &format!("/api/v1/time-off/requests/{id}/approve"),
                json!({}),
            )
            .await;
        assert_eq!(s, 409, "{again}");

        let (s, c) = app
            .post(
                &format!("/api/v1/time-off/requests/{id}/cancel"),
                json!(null),
            )
            .await;
        assert_eq!(s, 200, "{c}");
        assert_eq!(c["status"], "cancelled");
        assert_eq!(balance(&app, &worker).await, 960);
    }

    #[tokio::test]
    async fn insufficient_balance_is_422_and_owner_can_override_on_approval() {
        let app = TestApp::new().await;
        let (worker, ty) = setup(&app).await;
        let (s, body) = app
            .post(
                "/api/v1/time-off/requests",
                json!({ "worker_id": worker, "type_id": ty, "days": [day("2030-07-01", 1000)] }),
            )
            .await;
        assert_eq!(s, 422, "{body}");
        assert_eq!(body["error"]["fields"][0]["message"], "not enough balance");

        let (s, body) = app
            .post(
                "/api/v1/time-off/requests",
                json!({ "worker_id": worker, "type_id": ty, "days": [day("2030-07-01", 960)] }),
            )
            .await;
        assert_eq!(s, 201, "{body}");
        let id = body["id"].as_str().unwrap().to_string();
        let (s, body) = app
            .post(
                &format!("/api/v1/workers/{worker}/time-off/adjust"),
                json!({ "type_id": ty, "minutes": -960, "note": "Clawback" }),
            )
            .await;
        assert_eq!(s, 201, "{body}");

        let (s, body) = app
            .post(
                &format!("/api/v1/time-off/requests/{id}/approve"),
                json!({}),
            )
            .await;
        assert_eq!(s, 422, "{body}");
        let (s, body) = app
            .post(
                &format!("/api/v1/time-off/requests/{id}/approve"),
                json!({ "allow_negative": true }),
            )
            .await;
        assert_eq!(s, 200, "{body}");
        assert_eq!(balance(&app, &worker).await, -960);
    }

    #[tokio::test]
    async fn deny_needs_a_note_and_a_permission() {
        let app = TestApp::new().await;
        let (worker, ty) = setup(&app).await;
        let (_, body) = app
            .post(
                "/api/v1/time-off/requests",
                json!({ "worker_id": worker, "type_id": ty, "days": [day("2030-07-01", 480)] }),
            )
            .await;
        let id = body["id"].as_str().unwrap().to_string();

        let (s, body) = app
            .post(
                &format!("/api/v1/time-off/requests/{id}/deny"),
                json!({ "note": " " }),
            )
            .await;
        assert_eq!(s, 422, "{body}");

        let employee = app.token_for(&["employee"]).await;
        let (s, body) = app
            .post_as(
                &format!("/api/v1/time-off/requests/{id}/deny"),
                &employee,
                json!({ "note": "No" }),
            )
            .await;
        assert_eq!(s, 403, "{body}");

        let (s, body) = app
            .post(
                &format!("/api/v1/time-off/requests/{id}/deny"),
                json!({ "note": "Team offsite" }),
            )
            .await;
        assert_eq!(s, 200, "{body}");
        assert_eq!(body["status"], "denied");
    }

    #[tokio::test]
    async fn unknown_fields_are_422() {
        let app = TestApp::new().await;
        let (worker, ty) = setup(&app).await;
        let (s, body) = app
            .post(
                "/api/v1/time-off/requests",
                json!({
                    "worker_id": worker, "type_id": ty, "days": [day("2030-07-01", 60)],
                    "status": "approved"
                }),
            )
            .await;
        assert_eq!(s, 422, "{body}");
    }

    #[tokio::test]
    async fn calendar_lists_pending_and_approved_in_range() {
        let app = TestApp::new().await;
        let (worker, ty) = setup(&app).await;
        let (_, a) = app
            .post(
                "/api/v1/time-off/requests",
                json!({ "worker_id": worker, "type_id": ty, "days": [day("2030-07-01", 60)] }),
            )
            .await;
        let (_, b) = app
            .post(
                "/api/v1/time-off/requests",
                json!({ "worker_id": worker, "type_id": ty, "days": [day("2030-08-01", 60)] }),
            )
            .await;
        app.post(
            &format!(
                "/api/v1/time-off/requests/{}/deny",
                b["id"].as_str().unwrap()
            ),
            json!({ "note": "No" }),
        )
        .await;
        let (s, cal) = app
            .get("/api/v1/time-off/calendar?from=2030-06-01&to=2030-07-31")
            .await;
        assert_eq!(s, 200, "{cal}");
        let ids: Vec<&str> = cal
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, vec![a["id"].as_str().unwrap()]);

        let (s, body) = app.get("/api/v1/time-off/calendar?from=2030-06-01").await;
        assert_eq!(s, 422, "{body}");
    }

    #[tokio::test]
    async fn my_requests_need_a_linked_worker() {
        let app = TestApp::new().await;
        let (worker, ty) = setup(&app).await;
        let (s, body) = app
            .post(
                "/api/v1/me/time-off/requests",
                json!({ "type_id": ty, "days": [day("2030-07-01", 60)] }),
            )
            .await;
        assert_eq!(s, 403, "{body}");

        let (s, u) = app
            .post(
                "/api/v1/users",
                json!({ "email": "ada-login@test.dev", "display_name": "Ada", "roles": ["employee"], "worker_id": worker }),
            )
            .await;
        assert_eq!(s, 201, "{u}");
        let (s, t) = app
            .post(
                "/api/v1/tokens",
                json!({ "user_id": u["id"], "name": "t", "actor_type": "user" }),
            )
            .await;
        assert_eq!(s, 201, "{t}");
        let token = t["token"].as_str().unwrap().to_string();

        let (s, body) = app
            .post_as(
                "/api/v1/me/time-off/requests",
                &token,
                json!({ "type_id": ty, "days": [day("2030-07-01", 60)] }),
            )
            .await;
        assert_eq!(s, 201, "{body}");
        assert_eq!(body["worker_id"], worker.as_str());

        let (s, mine) = app.get_as("/api/v1/me/time-off/requests", &token).await;
        assert_eq!(s, 200, "{mine}");
        assert_eq!(mine.as_array().unwrap().len(), 1);

        let (s, body) = app
            .post_as(
                "/api/v1/me/time-off/requests",
                &token,
                json!({ "type_id": ty, "days": [day("2030-07-01", 60)], "worker_id": worker }),
            )
            .await;
        assert_eq!(s, 422, "{body}");
    }
}
