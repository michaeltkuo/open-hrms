//! Events, shifts and assignments (WP-302). Thin handlers over `hrms_store::scheduling`.
//! Bad query strings use the standard error shape, like request bodies do.
use axum::Router;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use chrono::NaiveDate;
use hrms_core::scheduling::*;
use hrms_core::{Error, FieldError};
use hrms_store::scheduling as store;
use serde::Deserialize;
use uuid::Uuid;

use crate::AppState;
use crate::error::{ApiError, ApiResult};
use crate::extract::{Auth, Json};

type Out<T> = ApiResult<axum::Json<T>>;
type Created<T> = ApiResult<(StatusCode, axum::Json<T>)>;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/events", get(list_events).post(create_event))
        .route("/events/{id}", get(get_event).patch(update_event))
        .route("/events/{id}/cancel", post(cancel_event))
        .route("/shifts", get(list_shifts).post(create_shift))
        .route("/shifts/publish", post(publish_shifts))
        .route("/shifts/{id}", get(get_shift).patch(update_shift))
        .route("/shifts/{id}/cancel", post(cancel_shift))
        .route("/shifts/{id}/assign", post(assign))
        .route("/shifts/{id}/unassign", post(unassign))
        .route("/me/shifts", get(my_shifts))
        .route("/me/roles", get(my_roles))
}

/// Query string for `GET /events` and `GET /me/shifts`.
#[derive(Deserialize)]
struct DateRange {
    from: Option<NaiveDate>,
    to: Option<NaiveDate>,
}

/// Body of `POST /shifts/publish`.
#[derive(Deserialize)]
struct PublishBody {
    ids: Vec<Uuid>,
}

/// Body of `POST /shifts/{id}/assign` and `/unassign`.
#[derive(Deserialize)]
struct WorkerBody {
    worker_id: Uuid,
}

fn query<T>(q: Result<Query<T>, QueryRejection>) -> ApiResult<T> {
    q.map(|Query(v)| v).map_err(|e| {
        ApiError(Error::Validation(vec![FieldError::new(
            "_query",
            e.body_text(),
        )]))
    })
}

async fn list_events(
    State(s): State<AppState>,
    Auth(a): Auth,
    q: Result<Query<DateRange>, QueryRejection>,
) -> Out<Vec<Event>> {
    let r = query(q)?;
    Ok(axum::Json(
        store::list_events(&s.store, &a, r.from, r.to).await?,
    ))
}
async fn create_event(
    State(s): State<AppState>,
    Auth(a): Auth,
    Json(i): Json<NewEvent>,
) -> Created<Event> {
    Ok((
        StatusCode::CREATED,
        axum::Json(store::create_event(&s.store, &a, i).await?),
    ))
}
async fn get_event(State(s): State<AppState>, Auth(a): Auth, Path(id): Path<Uuid>) -> Out<Event> {
    Ok(axum::Json(store::get_event(&s.store, &a, id).await?))
}
async fn update_event(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    Json(i): Json<UpdateEvent>,
) -> Out<Event> {
    Ok(axum::Json(store::update_event(&s.store, &a, id, i).await?))
}
async fn cancel_event(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<Event> {
    Ok(axum::Json(store::cancel_event(&s.store, &a, id).await?))
}

async fn list_shifts(
    State(s): State<AppState>,
    Auth(a): Auth,
    q: Result<Query<ShiftFilter>, QueryRejection>,
) -> Out<Vec<ShiftView>> {
    let f = query(q)?;
    Ok(axum::Json(store::list_shifts(&s.store, &a, &f).await?))
}
async fn create_shift(
    State(s): State<AppState>,
    Auth(a): Auth,
    Json(i): Json<NewShift>,
) -> Created<Shift> {
    Ok((
        StatusCode::CREATED,
        axum::Json(store::create_shift(&s.store, &a, i).await?),
    ))
}
async fn get_shift(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<ShiftView> {
    Ok(axum::Json(store::get_shift(&s.store, &a, id).await?))
}
async fn update_shift(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    Json(i): Json<UpdateShift>,
) -> Out<Shift> {
    Ok(axum::Json(store::update_shift(&s.store, &a, id, i).await?))
}
async fn publish_shifts(
    State(s): State<AppState>,
    Auth(a): Auth,
    Json(body): Json<PublishBody>,
) -> Out<Vec<Shift>> {
    Ok(axum::Json(
        store::publish_shifts(&s.store, &a, &body.ids).await?,
    ))
}
async fn cancel_shift(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<Shift> {
    Ok(axum::Json(store::cancel_shift(&s.store, &a, id).await?))
}
async fn assign(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    Json(body): Json<WorkerBody>,
) -> Out<store::AssignResult> {
    Ok(axum::Json(
        store::assign_with_warnings(&s.store, &a, id, body.worker_id).await?,
    ))
}
async fn unassign(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    Json(body): Json<WorkerBody>,
) -> Out<Assignment> {
    Ok(axum::Json(
        store::unassign(&s.store, &a, id, body.worker_id).await?,
    ))
}
async fn my_shifts(
    State(s): State<AppState>,
    Auth(a): Auth,
    q: Result<Query<DateRange>, QueryRejection>,
) -> Out<Vec<MyShift>> {
    let r = query(q)?;
    Ok(axum::Json(
        store::my_shifts(&s.store, &a, r.from, r.to).await?,
    ))
}

async fn my_roles(State(s): State<AppState>, Auth(a): Auth) -> Out<Vec<JobRoleRef>> {
    Ok(axum::Json(store::my_roles(&s.store, &a).await?))
}

#[cfg(test)]
mod tests {
    use crate::testing::TestApp;
    use hrms_core::auth::AccessRole;
    use serde_json::{Value, json};

    /// Organization setup over HTTP: one employer, one location (New York), one job role.
    /// Returns (location id, role id).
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
        let (s, l) = app
            .post(
                "/api/v1/work-locations",
                json!({
                    "legal_employer_id": e["id"],
                    "name": "HQ",
                    "address": { "line1": "1 Main St", "city": "Orlando", "state": "FL", "postal_code": "32801" },
                    "time_zone": "America/New_York"
                }),
            )
            .await;
        assert_eq!(s, 201, "{l}");
        let (s, r) = app
            .post(
                "/api/v1/job-roles",
                json!({
                    "name": "Server",
                    "default_pay_basis": "per_shift",
                    "eligibility": "both",
                    "flsa_exempt_eligible": false
                }),
            )
            .await;
        assert_eq!(s, 201, "{r}");
        (
            l["id"].as_str().unwrap().to_string(),
            r["id"].as_str().unwrap().to_string(),
        )
    }

    fn shift_body(location: &str, role: &str, start: &str, end: &str) -> Value {
        json!({
            "location_id": location,
            "role_id": role,
            "starts_at": start,
            "ends_at": end,
            "unpaid_break_minutes": 30,
            "headcount": 2
        })
    }

    #[tokio::test]
    async fn event_and_shift_crud_over_http() {
        let app = TestApp::new().await;
        let (loc, role) = setup(&app).await;

        let (status, event) = app
            .post(
                "/api/v1/events",
                json!({ "name": "Gala", "location_id": loc, "starts_on": "2026-12-12", "ends_on": "2026-12-12" }),
            )
            .await;
        assert_eq!(status, 201, "{event}");
        assert_eq!(event["status"], "draft");
        let event_id = event["id"].as_str().unwrap().to_string();

        let (status, shift) = app
            .post("/api/v1/shifts", {
                let mut b = shift_body(&loc, &role, "2026-12-12T14:00:00Z", "2026-12-12T22:00:00Z");
                b["event_id"] = json!(event_id);
                b
            })
            .await;
        assert_eq!(status, 201, "{shift}");
        assert_eq!(shift["status"], "draft");
        assert_eq!(shift["fill_method"], "assign");
        let shift_id = shift["id"].as_str().unwrap().to_string();

        let (status, view) = app.get(&format!("/api/v1/shifts/{shift_id}")).await;
        assert_eq!(status, 200);
        assert_eq!(view["open_slots"], 2);
        assert_eq!(view["assigned"].as_array().unwrap().len(), 0);

        let (status, body) = app
            .patch(
                &format!("/api/v1/shifts/{shift_id}"),
                json!({ "headcount": 3 }),
            )
            .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["headcount"], 3);

        let (status, body) = app.get("/api/v1/shifts?status=draft").await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body.as_array().unwrap().len(), 1);

        let (status, body) = app
            .get("/api/v1/events?from=2026-12-01&to=2026-12-31")
            .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body.as_array().unwrap().len(), 1);

        let (status, body) = app
            .post("/api/v1/shifts/publish", json!({ "ids": [shift_id] }))
            .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body[0]["status"], "published");

        let (status, body) = app
            .post(&format!("/api/v1/shifts/{shift_id}/cancel"), json!({}))
            .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["status"], "cancelled");

        let (status, body) = app
            .post(&format!("/api/v1/events/{event_id}/cancel"), json!({}))
            .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["status"], "cancelled");
    }

    #[tokio::test]
    async fn validation_errors_use_standard_shape() {
        let app = TestApp::new().await;
        let (loc, role) = setup(&app).await;
        let (status, body) = app
            .post(
                "/api/v1/shifts",
                shift_body(&loc, &role, "2026-12-12T22:00:00Z", "2026-12-12T14:00:00Z"),
            )
            .await;
        assert_eq!(status, 422);
        assert_eq!(body["error"]["code"], "validation");
        assert_eq!(body["error"]["fields"][0]["field"], "ends_at");

        let (status, body) = app
            .get("/api/v1/events?from=2026-12-13&to=2026-12-12")
            .await;
        assert_eq!(status, 422, "{body}");
        assert_eq!(body["error"]["code"], "validation");

        let (status, body) = app.get("/api/v1/events?from=not-a-date").await;
        assert_eq!(status, 422, "{body}");
        assert_eq!(body["error"]["fields"][0]["field"], "_query");
    }

    #[tokio::test]
    async fn publish_and_assign_conflicts_map_to_http_codes() {
        let app = TestApp::new().await;
        let (loc, role) = setup(&app).await;
        let (status, shift) = app
            .post("/api/v1/shifts", {
                let mut b = shift_body(&loc, &role, "2026-12-12T14:00:00Z", "2026-12-12T22:00:00Z");
                b["headcount"] = json!(1);
                b
            })
            .await;
        assert_eq!(status, 201, "{shift}");
        let shift_id = shift["id"].as_str().unwrap().to_string();
        // Unknown worker: validation error on worker_id.
        let (status, body) = app
            .post(
                &format!("/api/v1/shifts/{shift_id}/assign"),
                json!({ "worker_id": "00000000-0000-0000-0000-000000000001" }),
            )
            .await;
        assert_eq!(status, 422, "{body}");
        assert_eq!(body["error"]["fields"][0]["field"], "worker_id");
        // Empty publish list is a validation error.
        let (status, _) = app
            .post("/api/v1/shifts/publish", json!({ "ids": [] }))
            .await;
        assert_eq!(status, 422);
    }

    #[tokio::test]
    async fn worker_lists_own_published_shifts() {
        let app = TestApp::new().await;
        let (loc, role) = setup(&app).await;
        let employer = hrms_store::organization::list_legal_employers(
            &app.state.store,
            &hrms_store::users::authenticate(&app.state.store, &app.token)
                .await
                .unwrap(),
        )
        .await
        .unwrap()
        .remove(0);
        let owner = hrms_store::users::authenticate(&app.state.store, &app.token)
            .await
            .unwrap();
        let w = hrms_store::workers::create_worker(
            &app.state.store,
            &owner,
            hrms_core::workers::NewWorker {
                legal_first_name: "Ana".into(),
                legal_middle_name: None,
                legal_last_name: "Lee".into(),
                preferred_name: None,
                email: None,
                phone: None,
                address: None,
                custom_fields: Default::default(),
                worker_type: hrms_core::workers::WorkerType::Employee,
                status: hrms_core::workers::WorkerStatus::Candidate,
                legal_employer_id: employer.id,
                home_location_id: None,
                department_id: None,
                manager_id: None,
                flsa_status: Some(hrms_core::workers::FlsaStatus::NonExempt),
                contractor_entity: None,
                business_name: None,
                start_date: None,
                end_date: None,
            },
        )
        .await
        .unwrap();
        sqlx::query("UPDATE workers SET status = 'active' WHERE id = ?")
            .bind(w.id)
            .execute(&app.state.store.pool)
            .await
            .unwrap();
        let worker_token = {
            let (s, u) = app
                .post(
                    "/api/v1/users",
                    json!({
                        "email": "ana@test.dev",
                        "display_name": "Ana",
                        "roles": [AccessRole::Employee.as_str()],
                        "worker_id": w.id
                    }),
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
            t["token"].as_str().unwrap().to_string()
        };

        let (status, shift) = app
            .post(
                "/api/v1/shifts",
                shift_body(&loc, &role, "2026-12-12T14:00:00Z", "2026-12-12T22:00:00Z"),
            )
            .await;
        assert_eq!(status, 201, "{shift}");
        let shift_id = shift["id"].as_str().unwrap().to_string();
        let (status, _) = app
            .post(
                &format!("/api/v1/shifts/{shift_id}/assign"),
                json!({ "worker_id": w.id }),
            )
            .await;
        assert_eq!(status, 200);

        let (status, body) = app.get_as("/api/v1/me/shifts", &worker_token).await;
        assert_eq!(status, 200);
        assert!(
            body.as_array().unwrap().is_empty(),
            "draft shifts are hidden"
        );

        let (status, _) = app
            .post("/api/v1/shifts/publish", json!({ "ids": [shift_id] }))
            .await;
        assert_eq!(status, 200);
        let (status, body) = app.get_as("/api/v1/me/shifts", &worker_token).await;
        assert_eq!(status, 200);
        assert_eq!(body.as_array().unwrap().len(), 1);

        // The schedule itself needs SchedulesRead: an employee token is refused.
        let (status, _) = app.get_as("/api/v1/shifts", &worker_token).await;
        assert_eq!(status, 403);
    }

    #[tokio::test]
    async fn accountant_reads_but_cannot_write() {
        let app = TestApp::new().await;
        let (loc, role) = setup(&app).await;
        let accountant = app.token_for(&["accountant"]).await;
        let (status, _) = app.get_as("/api/v1/events", &accountant).await;
        assert_eq!(status, 200);
        let (status, _) = app
            .post_as(
                "/api/v1/shifts",
                &accountant,
                shift_body(&loc, &role, "2026-12-12T14:00:00Z", "2026-12-12T22:00:00Z"),
            )
            .await;
        assert_eq!(status, 403);
    }
}
