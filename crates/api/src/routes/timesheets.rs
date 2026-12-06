//! Timesheets per pay period (WP-306). Thin handlers over `hrms_store::timesheets`.
//!
//! Workers see their own timesheet; `TimeRead` sees everyone's and `TimeManage` reviews them. The store
//! decides every permission.
use axum::Router;
use axum::routing::{get, post};
use hrms_core::timesheets::*;
use hrms_store::timesheets as store;
use uuid::Uuid;

use crate::AppState;
use crate::error::ApiResult;
use crate::extract::{Auth, Json, Path, Query};

type Out<T> = ApiResult<axum::Json<T>>;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/timesheets", get(list))
        .route("/timesheets/bulk-approve", post(bulk_approve))
        .route("/timesheets/{id}/submit", post(submit))
        .route("/timesheets/{id}/approve", post(approve))
        .route("/timesheets/{id}/reject", post(reject))
        .route("/timesheets/{id}/comment", post(comment))
        .route(
            "/workers/{id}/timesheets/{period_id}",
            get(for_worker_period),
        )
        .route("/me/timesheet", get(me))
}

/// `GET /timesheets?period_id=&status=&worker_id=`.
async fn list(
    axum::extract::State(s): axum::extract::State<AppState>,
    Auth(a): Auth,
    Query(f): Query<TimesheetFilter>,
) -> Out<Vec<Timesheet>> {
    Ok(axum::Json(store::list(&s.store, &a, f).await?))
}

/// `GET /workers/{id}/timesheets/{period_id}`: creates the draft on first read.
async fn for_worker_period(
    axum::extract::State(s): axum::extract::State<AppState>,
    Auth(a): Auth,
    Path((worker_id, period_id)): Path<(Uuid, Uuid)>,
) -> Out<TimesheetView> {
    Ok(axum::Json(
        store::get_or_create(&s.store, &a, worker_id, period_id).await?,
    ))
}

/// `GET /me/timesheet`: the timesheet for the pay period containing today.
async fn me(
    axum::extract::State(s): axum::extract::State<AppState>,
    Auth(a): Auth,
) -> Out<TimesheetView> {
    Ok(axum::Json(store::current_for_me(&s.store, &a).await?))
}

/// `POST /timesheets/{id}/submit`.
async fn submit(
    axum::extract::State(s): axum::extract::State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<Timesheet> {
    Ok(axum::Json(store::submit(&s.store, &a, id).await?))
}

/// `POST /timesheets/{id}/approve`.
async fn approve(
    axum::extract::State(s): axum::extract::State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<Timesheet> {
    Ok(axum::Json(store::approve(&s.store, &a, id).await?))
}

/// `POST /timesheets/{id}/reject` with `{"text": "..."}`. The text is required.
async fn reject(
    axum::extract::State(s): axum::extract::State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    Json(body): Json<CommentInput>,
) -> Out<Timesheet> {
    Ok(axum::Json(
        store::reject(&s.store, &a, id, &body.text).await?,
    ))
}

/// `POST /timesheets/{id}/comment` with `{"text": "..."}`.
async fn comment(
    axum::extract::State(s): axum::extract::State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    Json(body): Json<CommentInput>,
) -> Out<Timesheet> {
    Ok(axum::Json(
        store::comment(&s.store, &a, id, &body.text).await?,
    ))
}

/// `POST /timesheets/bulk-approve` with `{"ids": [...]}`. One result per id; failures do not stop the rest.
async fn bulk_approve(
    axum::extract::State(s): axum::extract::State<AppState>,
    Auth(a): Auth,
    Json(body): Json<BulkApproveInput>,
) -> Out<Vec<BulkResult>> {
    Ok(axum::Json(
        store::bulk_approve(&s.store, &a, &body.ids).await?,
    ))
}

#[cfg(test)]
mod tests {
    use crate::testing::TestApp;
    use serde_json::{Value, json};

    /// Employer, location, worker (Ada) with an hourly agreement on a role, and a semi-monthly schedule.
    /// Returns the worker id.
    async fn fixture(app: &TestApp) -> String {
        let addr = json!({ "line1": "1 Main St", "city": "Orlando", "state": "FL", "postal_code": "32801" });
        let (s, e) = app
            .post(
                "/api/v1/legal-employers",
                json!({ "name": "Studio LLC", "address": addr }),
            )
            .await;
        assert_eq!(s, 201, "{e}");
        let (s, l) = app
            .post(
                "/api/v1/work-locations",
                json!({
                    "legal_employer_id": e["id"], "name": "HQ", "time_zone": "America/New_York",
                    "address": addr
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
        let (s, role) = app
            .post(
                "/api/v1/job-roles",
                json!({
                    "name": "Second Shooter", "default_pay_basis": "hourly",
                    "eligibility": "both", "eeo1_category": "professionals"
                }),
            )
            .await;
        assert_eq!(s, 201, "{role}");
        let (s, a) = app
            .post(
                &format!("/api/v1/workers/{worker}/agreements"),
                json!({
                    "effective_date": "2026-01-01",
                    "lines": [{ "role_id": role["id"], "basis": "hourly", "amount": 2500, "overtime_eligible": true }]
                }),
            )
            .await;
        assert_eq!(s, 201, "{a}");
        let (s, sch) = app
            .post(
                "/api/v1/pay-schedules",
                json!({
                    "legal_employer_id": e["id"], "name": "Semi-monthly", "frequency": "semi_monthly",
                    "anchor_start": "2026-01-01", "pay_day_offset_days": 5
                }),
            )
            .await;
        assert_eq!(s, 201, "{sch}");
        worker
    }

    /// A person token with the given roles, linked to `worker` when one is given.
    async fn person(app: &TestApp, worker: Option<&str>, roles: &[&str]) -> String {
        let email = format!("{}@test.dev", hrms_core::ids::new_id());
        let (s, u) = app
            .post(
                "/api/v1/users",
                json!({ "email": email, "display_name": "U", "roles": roles, "worker_id": worker }),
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
    async fn timesheet_review_flow_over_http() {
        let app = TestApp::new().await;
        let worker = fixture(&app).await;
        let worker_token = person(&app, Some(&worker), &["employee"]).await;

        // The current pay period's timesheet, created as a draft on first read.
        let (s, ts): (u16, Value) = app.get_as("/api/v1/me/timesheet", &worker_token).await;
        assert_eq!(s, 200, "{ts}");
        let id = ts["timesheet"]["id"].as_str().unwrap().to_string();
        let period = ts["period"]["id"].as_str().unwrap().to_string();
        assert_eq!(ts["timesheet"]["status"], "draft");
        assert_eq!(ts["total"], 0);

        // The worker submits their own timesheet.
        let (s, body) = app
            .post_as(
                &format!("/api/v1/timesheets/{id}/submit"),
                &worker_token,
                json!({}),
            )
            .await;
        assert_eq!(s, 200, "{body}");
        assert_eq!(body["status"], "submitted");

        // A worker cannot approve.
        let (s, _) = app
            .post_as(
                &format!("/api/v1/timesheets/{id}/approve"),
                &worker_token,
                json!({}),
            )
            .await;
        assert_eq!(s, 403);

        // Rejection needs text; the note is kept.
        let (s, _) = app
            .post(
                &format!("/api/v1/timesheets/{id}/reject"),
                json!({ "text": " " }),
            )
            .await;
        assert_eq!(s, 422);
        let (s, body) = app
            .post(
                &format!("/api/v1/timesheets/{id}/reject"),
                json!({ "text": "Fix Friday" }),
            )
            .await;
        assert_eq!(s, 200, "{body}");
        assert_eq!(body["status"], "draft");
        assert_eq!(body["comments"][0]["text"], "Fix Friday");

        let (s, _) = app
            .post_as(
                &format!("/api/v1/timesheets/{id}/submit"),
                &worker_token,
                json!({}),
            )
            .await;
        assert_eq!(s, 200);
        let (s, body) = app
            .post(&format!("/api/v1/timesheets/{id}/approve"), json!({}))
            .await;
        assert_eq!(s, 200, "{body}");
        assert_eq!(body["status"], "approved");

        // Bulk approval reports each id; the approved one now conflicts, the unknown one is not found.
        let (s, body) = app
            .post(
                "/api/v1/timesheets/bulk-approve",
                json!({ "ids": [id, "00000000-0000-0000-0000-000000000001"] }),
            )
            .await;
        assert_eq!(s, 200, "{body}");
        assert_eq!(body[0]["ok"], false);
        assert_eq!(body[1]["ok"], false);
        assert!(body[1]["error"].is_string());

        // Unknown fields are refused.
        let (s, _) = app
            .post(
                &format!("/api/v1/timesheets/{id}/comment"),
                json!({ "text": "a", "extra": 1 }),
            )
            .await;
        assert_eq!(s, 422);

        let (s, body) = app
            .get(&format!(
                "/api/v1/timesheets?period_id={period}&status=approved"
            ))
            .await;
        assert_eq!(s, 200, "{body}");
        assert_eq!(body.as_array().unwrap().len(), 1);
        let (s, _) = app.get("/api/v1/timesheets?status=paid").await;
        assert_eq!(s, 422);

        // The worker sees only their own timesheet, and cannot ask for someone else's.
        let (s, body) = app.get_as("/api/v1/timesheets", &worker_token).await;
        assert_eq!(s, 200, "{body}");
        assert_eq!(body.as_array().unwrap().len(), 1);
        let (s, _) = app
            .get_as(
                "/api/v1/timesheets?worker_id=00000000-0000-0000-0000-000000000009",
                &worker_token,
            )
            .await;
        assert_eq!(s, 403);
    }

    #[tokio::test]
    async fn timesheets_need_a_worker_or_time_read() {
        let app = TestApp::new().await;
        let worker = fixture(&app).await;
        // The owner has no worker record, so there is no "my timesheet".
        let (s, _) = app.get("/api/v1/me/timesheet").await;
        assert_eq!(s, 403);

        // An employee with no worker record can read nothing.
        let (s, _) = app
            .get_as(
                "/api/v1/timesheets",
                &person(&app, None, &["employee"]).await,
            )
            .await;
        assert_eq!(s, 403);

        // An accountant reads everyone's; an unknown period is not found.
        let accountant = person(&app, None, &["accountant"]).await;
        let (s, body) = app.get_as("/api/v1/timesheets", &accountant).await;
        assert_eq!(s, 200, "{body}");
        assert!(body.as_array().unwrap().is_empty());
        let (s, _) = app
            .get_as(
                &format!(
                    "/api/v1/workers/{worker}/timesheets/00000000-0000-0000-0000-000000000001"
                ),
                &accountant,
            )
            .await;
        assert_eq!(s, 404);
    }
}
