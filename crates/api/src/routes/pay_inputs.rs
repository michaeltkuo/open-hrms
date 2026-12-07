//! Pay inputs (WP-405). Thin handlers over `hrms_store::pay_inputs`.
use axum::Router;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use hrms_core::pay_inputs::*;
use hrms_store::pay_inputs as store;
use uuid::Uuid;

use crate::AppState;
use crate::error::ApiResult;
use crate::extract::{Auth, Json, Path, Query};

type Out<T> = ApiResult<axum::Json<T>>;
type Created<T> = ApiResult<(StatusCode, axum::Json<T>)>;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/pay-inputs", get(list).post(create))
        .route("/pay-inputs/{id}", axum::routing::patch(update))
        .route("/pay-inputs/{id}/approve", post(approve))
        .route("/pay-inputs/{id}/reject", post(reject))
        .route("/me/pay-inputs", get(list_mine).post(create_mine))
}

async fn list(
    State(s): State<AppState>,
    Auth(a): Auth,
    Query(q): Query<PayInputFilter>,
) -> Out<Vec<PayInput>> {
    Ok(axum::Json(store::list_pay_inputs(&s.store, &a, &q).await?))
}

async fn create(
    State(s): State<AppState>,
    Auth(a): Auth,
    Json(i): Json<NewPayInput>,
) -> Created<PayInput> {
    Ok((
        StatusCode::CREATED,
        axum::Json(store::create_pay_input(&s.store, &a, i).await?),
    ))
}

async fn update(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    Json(i): Json<UpdatePayInput>,
) -> Out<PayInput> {
    Ok(axum::Json(
        store::update_pay_input(&s.store, &a, id, i).await?,
    ))
}

async fn approve(State(s): State<AppState>, Auth(a): Auth, Path(id): Path<Uuid>) -> Out<PayInput> {
    Ok(axum::Json(
        store::approve_pay_input(&s.store, &a, id).await?,
    ))
}

async fn reject(State(s): State<AppState>, Auth(a): Auth, Path(id): Path<Uuid>) -> Out<PayInput> {
    Ok(axum::Json(store::reject_pay_input(&s.store, &a, id).await?))
}

/// Query of `GET /me/pay-inputs`. The worker is always the signed-in account's own.
#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct MyQuery {
    from: Option<chrono::NaiveDate>,
    to: Option<chrono::NaiveDate>,
    status: Option<InputStatus>,
}

async fn list_mine(
    State(s): State<AppState>,
    Auth(a): Auth,
    Query(q): Query<MyQuery>,
) -> Out<Vec<PayInput>> {
    Ok(axum::Json(
        store::list_my_pay_inputs(&s.store, &a, q.from, q.to, q.status).await?,
    ))
}

async fn create_mine(
    State(s): State<AppState>,
    Auth(a): Auth,
    Json(i): Json<NewMyPayInput>,
) -> Created<PayInput> {
    Ok((
        StatusCode::CREATED,
        axum::Json(store::create_my_pay_input(&s.store, &a, i).await?),
    ))
}

#[cfg(test)]
mod tests {
    use crate::testing::TestApp;
    use serde_json::{Value, json};

    /// Creates an employer, a location, and an employee with a user login. Returns (worker_id, employee token).
    async fn employee(app: &TestApp) -> (String, String) {
        let (s, e) = app
            .post(
                "/api/v1/legal-employers",
                json!({ "name": "Studio LLC", "address": addr() }),
            )
            .await;
        assert_eq!(s, 201, "{e}");
        let (s, l) = app
            .post(
                "/api/v1/work-locations",
                json!({ "legal_employer_id": e["id"], "name": "HQ", "address": addr(), "time_zone": "America/New_York" }),
            )
            .await;
        assert_eq!(s, 201, "{l}");
        let (s, w) = app
            .post(
                "/api/v1/workers",
                json!({
                    "legal_first_name": "Ada", "legal_last_name": "Lovelace",
                    "worker_type": "employee", "status": "candidate",
                    "legal_employer_id": e["id"], "home_location_id": l["id"],
                    "flsa_status": "non_exempt"
                }),
            )
            .await;
        assert_eq!(s, 201, "{w}");
        let worker_id = w["id"].as_str().unwrap().to_string();
        let email = format!("{}@test.dev", hrms_core::ids::new_id());
        let (s, u) = app
            .post(
                "/api/v1/users",
                json!({ "email": email, "display_name": "Ada", "roles": ["employee"], "worker_id": worker_id }),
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
        (worker_id, t["token"].as_str().unwrap().to_string())
    }

    fn addr() -> Value {
        json!({ "line1": "1 Main St", "city": "Orlando", "state": "FL", "postal_code": "32801" })
    }

    #[tokio::test]
    async fn self_units_submit_then_owner_approves() {
        let app = TestApp::new().await;
        let (worker, token) = employee(&app).await;
        let (s, body) = app
            .post_as(
                "/api/v1/me/pay-inputs",
                &token,
                json!({ "date": "2026-03-02", "kind": { "type": "units", "role_id": null, "quantity": 4, "unit_label": "classes" } }),
            )
            .await;
        assert_eq!(s, 201, "{body}");
        assert_eq!(body["status"], "submitted");
        assert_eq!(body["worker_id"], worker);
        let id = body["id"].as_str().unwrap().to_string();

        let (s, body) = app
            .post(&format!("/api/v1/pay-inputs/{id}/approve"), json!({}))
            .await;
        assert_eq!(s, 200, "{body}");
        assert_eq!(body["status"], "approved");

        // Frozen once approved.
        let (s, body) = app
            .patch(
                &format!("/api/v1/pay-inputs/{id}"),
                json!({ "date": "2026-03-03" }),
            )
            .await;
        assert_eq!(s, 409, "{body}");
        assert_eq!(body["error"]["code"], "conflict");
    }

    #[tokio::test]
    async fn employee_cannot_submit_a_bonus_or_for_someone_else() {
        let app = TestApp::new().await;
        let (worker, token) = employee(&app).await;
        let (s, body) = app
            .post_as(
                "/api/v1/me/pay-inputs",
                &token,
                json!({ "date": "2026-03-02", "kind": { "type": "bonus", "discretionary": false }, "amount": 5000 }),
            )
            .await;
        assert_eq!(s, 403, "{body}");
        let (s, body) = app
            .post_as(
                "/api/v1/pay-inputs",
                &token,
                json!({ "worker_id": worker, "date": "2026-03-02", "kind": { "type": "adjustment" }, "amount": -5, "note": "x" }),
            )
            .await;
        assert_eq!(s, 403, "{body}");
    }

    #[tokio::test]
    async fn commission_without_commission_line_is_422() {
        let app = TestApp::new().await;
        let (worker, _) = employee(&app).await;
        let (s, body) = app
            .post(
                "/api/v1/pay-inputs",
                json!({ "worker_id": worker, "date": "2026-03-02",
                        "kind": { "type": "commission_sale", "basis": "booked", "revenue": 100000, "reference": "INV-1" } }),
            )
            .await;
        assert_eq!(s, 422, "{body}");
        assert_eq!(body["error"]["code"], "validation");
        assert_eq!(body["error"]["fields"][0]["field"], "kind");
    }

    #[tokio::test]
    async fn bad_body_fields_are_rejected() {
        let app = TestApp::new().await;
        let (worker, _) = employee(&app).await;
        let (s, body) = app
            .post(
                "/api/v1/pay-inputs",
                json!({ "worker_id": worker, "date": "2026-03-02", "kind": { "type": "adjustment" }, "amount": -5, "note": "fix", "approved": true }),
            )
            .await;
        assert_eq!(s, 422, "{body}");
        let (s, body) = app.get("/api/v1/pay-inputs?status=paid").await;
        assert_eq!(s, 422, "{body}");
    }

    #[tokio::test]
    async fn owner_lists_and_employee_sees_only_own() {
        let app = TestApp::new().await;
        let (worker, token) = employee(&app).await;
        let (s, _) = app
            .post(
                "/api/v1/pay-inputs",
                json!({ "worker_id": worker, "date": "2026-03-02", "kind": { "type": "bonus", "discretionary": false }, "amount": 2500 }),
            )
            .await;
        assert_eq!(s, 201);
        let (s, body) = app
            .get("/api/v1/pay-inputs?from=2026-03-01&to=2026-03-31")
            .await;
        assert_eq!(s, 200);
        assert_eq!(body.as_array().unwrap().len(), 1);
        // The employee sees the bonus filed for their own worker, and nothing for other workers.
        let (s, body) = app.get_as("/api/v1/me/pay-inputs", &token).await;
        assert_eq!(s, 200, "{body}");
        assert_eq!(body.as_array().unwrap().len(), 1);
        assert_eq!(body[0]["worker_id"], worker);
        let (s, body) = app
            .get_as("/api/v1/me/pay-inputs?status=approved", &token)
            .await;
        assert_eq!(s, 200, "{body}");
        assert!(body.as_array().unwrap().is_empty());
        let (s, _) = app.get_as("/api/v1/pay-inputs", &token).await;
        assert_eq!(s, 403);
    }
}
