//! Time clock and time entries (WP-305). Thin handlers: parse, call the store, shape the response.
//!
//! Clock endpoints are for people acting for their own worker record. Entry endpoints accept self-service
//! (own worker) or `TimeRead` / `TimeManage` as the store decides.
use axum::Router;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use chrono::NaiveDate;
use hrms_core::time_entries::*;
use hrms_core::{Error, FieldError};
use hrms_store::time_entries as store;
use serde::Deserialize;
use uuid::Uuid;

use crate::AppState;
use crate::error::{ApiError, ApiResult};
use crate::extract::{Auth, Json};

type Out<T> = ApiResult<axum::Json<T>>;
type Created<T> = ApiResult<(StatusCode, axum::Json<T>)>;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/me/clock", get(my_clock))
        .route("/me/clock/in", post(clock_in))
        .route("/me/clock/out", post(clock_out))
        .route("/me/clock/break/start", post(start_break))
        .route("/me/clock/break/end", post(end_break))
        .route("/time-entries", get(list_entries).post(create_entry))
        .route("/time-entries/{id}", get(get_entry).patch(update_entry))
        .route("/time-entries/{id}/void", post(void_entry))
        .route("/time-entries/{id}/history", get(entry_history))
}

/// `PATCH /time-entries/{id}`: the changed fields plus the reason for the change.
#[derive(Deserialize)]
struct UpdateBody {
    #[serde(flatten)]
    patch: UpdateTimeEntry,
    reason: String,
}

/// `POST /time-entries/{id}/void`.
#[derive(Deserialize)]
struct VoidBody {
    reason: String,
}

/// `GET /time-entries?worker_id=&from=&to=`. `from` and `to` are work dates, inclusive.
#[derive(Deserialize)]
struct ListQuery {
    worker_id: Option<Uuid>,
    from: NaiveDate,
    to: NaiveDate,
}

fn bad_query(e: QueryRejection) -> ApiError {
    ApiError(Error::Validation(vec![FieldError::new(
        "query",
        e.body_text(),
    )]))
}

async fn my_clock(State(s): State<AppState>, Auth(a): Auth) -> Out<Option<TimeEntry>> {
    Ok(axum::Json(store::current_open_entry(&s.store, &a).await?))
}

async fn clock_in(
    State(s): State<AppState>,
    Auth(a): Auth,
    Json(i): Json<ClockIn>,
) -> Created<TimeEntry> {
    Ok((
        StatusCode::CREATED,
        axum::Json(store::clock_in(&s.store, &a, i).await?),
    ))
}

async fn clock_out(State(s): State<AppState>, Auth(a): Auth) -> Out<TimeEntry> {
    Ok(axum::Json(store::clock_out(&s.store, &a).await?))
}

async fn start_break(
    State(s): State<AppState>,
    Auth(a): Auth,
    Json(i): Json<StartBreak>,
) -> Out<TimeEntry> {
    Ok(axum::Json(store::start_break(&s.store, &a, i.paid).await?))
}

async fn end_break(State(s): State<AppState>, Auth(a): Auth) -> Out<TimeEntry> {
    Ok(axum::Json(store::end_break(&s.store, &a).await?))
}

async fn list_entries(
    State(s): State<AppState>,
    Auth(a): Auth,
    q: Result<Query<ListQuery>, QueryRejection>,
) -> Out<Vec<EntryView>> {
    let Query(q) = q.map_err(bad_query)?;
    Ok(axum::Json(
        store::list_entries(&s.store, &a, q.worker_id, q.from, q.to).await?,
    ))
}

async fn create_entry(
    State(s): State<AppState>,
    Auth(a): Auth,
    Json(i): Json<NewTimeEntry>,
) -> Created<EntryView> {
    let entry = store::create_entry(&s.store, &a, i).await?;
    let view = store::get_entry_view(&s.store, &a, entry.id).await?;
    Ok((StatusCode::CREATED, axum::Json(view)))
}

async fn get_entry(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<EntryView> {
    Ok(axum::Json(store::get_entry_view(&s.store, &a, id).await?))
}

async fn update_entry(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    Json(b): Json<UpdateBody>,
) -> Out<EntryView> {
    store::update_entry(&s.store, &a, id, b.patch, &b.reason).await?;
    Ok(axum::Json(store::get_entry_view(&s.store, &a, id).await?))
}

async fn void_entry(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    Json(b): Json<VoidBody>,
) -> Out<EntryView> {
    store::void_entry(&s.store, &a, id, &b.reason).await?;
    Ok(axum::Json(store::get_entry_view(&s.store, &a, id).await?))
}

async fn entry_history(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<Vec<EntryRevision>> {
    Ok(axum::Json(store::entry_history(&s.store, &a, id).await?))
}

#[cfg(test)]
mod tests {
    use crate::testing::TestApp;
    use serde_json::{Value, json};

    /// Employer, Eastern location, worker, one job role on the worker's agreement and a second role that
    /// is not. Returns `(worker_id, on_agreement_role, off_agreement_role)`.
    async fn fixture(app: &TestApp) -> (String, String, String) {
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
        let worker = w["id"].as_str().unwrap().to_string();
        let (s, on) = app
            .post(
                "/api/v1/job-roles",
                json!({
                    "name": "Second Shooter", "default_pay_basis": "hourly",
                    "eligibility": "both", "eeo1_category": "professionals"
                }),
            )
            .await;
        assert_eq!(s, 201, "{on}");
        let (s, off) = app
            .post(
                "/api/v1/job-roles",
                json!({
                    "name": "Editor", "default_pay_basis": "hourly",
                    "eligibility": "both", "eeo1_category": "professionals"
                }),
            )
            .await;
        assert_eq!(s, 201, "{off}");
        let on_id = on["id"].as_str().unwrap().to_string();
        let (s, a) = app
            .post(
                &format!("/api/v1/workers/{worker}/agreements"),
                json!({
                    "effective_date": "2026-01-01",
                    "lines": [{ "role_id": on_id, "basis": "hourly", "amount": 2500, "overtime_eligible": true }]
                }),
            )
            .await;
        assert_eq!(s, 201, "{a}");
        (worker, on_id, off["id"].as_str().unwrap().to_string())
    }

    /// A person token linked to `worker`.
    async fn worker_token(app: &TestApp, worker: &str) -> String {
        let email = format!("{}@test.dev", hrms_core::ids::new_id());
        let (s, u) = app
            .post(
                "/api/v1/users",
                json!({ "email": email, "display_name": "Ada", "roles": ["employee"], "worker_id": worker }),
            )
            .await;
        assert_eq!(s, 201, "{u}");
        let (s, t) = app
            .post(
                "/api/v1/tokens",
                json!({ "user_id": u["id"], "name": "me", "actor_type": "user" }),
            )
            .await;
        assert_eq!(s, 201, "{t}");
        t["token"].as_str().unwrap().to_string()
    }

    #[tokio::test]
    async fn clock_flow_over_http() {
        let app = TestApp::new().await;
        let (worker, role, _) = fixture(&app).await;
        let token = worker_token(&app, &worker).await;

        let (s, body) = app
            .post_as("/api/v1/me/clock/in", &token, json!({ "role_id": role }))
            .await;
        assert_eq!(s, 201, "{body}");
        assert!(body["clock_out"].is_null());

        let (s, _) = app
            .post_as("/api/v1/me/clock/in", &token, json!({ "role_id": role }))
            .await;
        assert_eq!(s, 409);

        let (s, body) = app
            .request(axum::http::Method::GET, "/api/v1/me/clock", &token, None)
            .await;
        assert_eq!(s, 200);
        assert!(body["id"].is_string());

        let (s, _) = app
            .post_as(
                "/api/v1/me/clock/break/start",
                &token,
                json!({ "paid": false }),
            )
            .await;
        assert_eq!(s, 200);
        let (s, body) = app
            .request(
                axum::http::Method::POST,
                "/api/v1/me/clock/out",
                &token,
                None,
            )
            .await;
        assert_eq!(s, 200, "{body}");
        assert!(body["clock_out"].is_string());
        assert!(body["breaks"][0]["end"].is_string());

        let (s, body) = app
            .request(axum::http::Method::GET, "/api/v1/me/clock", &token, None)
            .await;
        assert_eq!(s, 200);
        assert!(body.is_null());
    }

    #[tokio::test]
    async fn clock_role_must_be_on_agreement() {
        let app = TestApp::new().await;
        let (worker, _, off) = fixture(&app).await;
        let token = worker_token(&app, &worker).await;
        let (s, body) = app
            .post_as("/api/v1/me/clock/in", &token, json!({ "role_id": off }))
            .await;
        assert_eq!(s, 422);
        assert_eq!(body["error"]["fields"][0]["field"], "role_id");
    }

    #[tokio::test]
    async fn agent_token_cannot_clock() {
        let app = TestApp::new().await;
        let (worker, role, _) = fixture(&app).await;
        let (s, u) = app
            .post(
                "/api/v1/users",
                json!({ "email": format!("{}@test.dev", hrms_core::ids::new_id()), "display_name": "Bot", "roles": ["employee"], "worker_id": worker }),
            )
            .await;
        assert_eq!(s, 201, "{u}");
        let (s, t) = app
            .post(
                "/api/v1/tokens",
                json!({ "user_id": u["id"], "name": "bot", "actor_type": "agent" }),
            )
            .await;
        assert_eq!(s, 201, "{t}");
        let agent = t["token"].as_str().unwrap().to_string();
        let (s, _) = app
            .post_as("/api/v1/me/clock/in", &agent, json!({ "role_id": role }))
            .await;
        assert_eq!(s, 403);
    }

    #[tokio::test]
    async fn manual_entry_edit_void_and_history_over_http() {
        let app = TestApp::new().await;
        let (worker, role, _) = fixture(&app).await;

        let (s, body) = app
            .post(
                "/api/v1/time-entries",
                json!({
                    "worker_id": worker, "role_id": role,
                    "clock_in": "2026-03-02T13:00:00Z", "clock_out": "2026-03-02T21:00:00Z",
                    "reason": "Phone clock was dead"
                }),
            )
            .await;
        assert_eq!(s, 201, "{body}");
        assert_eq!(body["entry"]["source"], "manual");
        assert_eq!(body["worked_minutes"], 480);
        let id = body["entry"]["id"].as_str().unwrap().to_string();

        let (s, body) = app
            .patch(
                &format!("/api/v1/time-entries/{id}"),
                json!({ "clock_out": "2026-03-02T22:00:00Z" }),
            )
            .await;
        assert_eq!(s, 422, "edit without reason: {body}");

        let (s, body) = app
            .patch(
                &format!("/api/v1/time-entries/{id}"),
                json!({ "clock_out": "2026-03-02T22:00:00Z", "reason": "Stayed for cleanup" }),
            )
            .await;
        assert_eq!(s, 200, "{body}");
        assert_eq!(body["worked_minutes"], 540);

        let (s, body) = app.get(&format!("/api/v1/time-entries/{id}/history")).await;
        assert_eq!(s, 200);
        let revisions: &Vec<Value> = body.as_array().unwrap();
        assert_eq!(revisions.len(), 1);
        assert_eq!(revisions[0]["reason"], "Stayed for cleanup");

        let (s, body) = app
            .get(&format!(
                "/api/v1/time-entries?worker_id={worker}&from=2026-03-01&to=2026-03-31"
            ))
            .await;
        assert_eq!(s, 200);
        assert_eq!(body.as_array().unwrap().len(), 1);

        let (s, _) = app
            .post(
                &format!("/api/v1/time-entries/{id}/void"),
                json!({ "reason": "Duplicate" }),
            )
            .await;
        assert_eq!(s, 200);
        let (s, body) = app.get(&format!("/api/v1/time-entries/{id}")).await;
        assert_eq!(s, 200);
        assert_eq!(body["entry"]["voided"], true);
    }

    #[tokio::test]
    async fn employee_cannot_list_everyone_and_missing_entries_are_404() {
        let app = TestApp::new().await;
        let (worker, _, _) = fixture(&app).await;
        let token = worker_token(&app, &worker).await;
        let (s, _) = app
            .get_as("/api/v1/time-entries?from=2026-03-01&to=2026-03-31", &token)
            .await;
        assert_eq!(s, 403);
        let (s, _) = app
            .get(&format!(
                "/api/v1/time-entries/{}",
                hrms_core::ids::new_id()
            ))
            .await;
        assert_eq!(s, 404);
    }
}
