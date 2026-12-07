//! Shift board (WP-303). Thin handlers over `hrms_store::shift_board`.
use axum::Router;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use hrms_core::scheduling::Assignment;
use hrms_core::shift_board::*;
use hrms_store::shift_board as store;
use uuid::Uuid;

use crate::AppState;
use crate::error::ApiResult;
use crate::extract::{Auth, Json, Path, Query};

type Out<T> = ApiResult<axum::Json<T>>;
type Created<T> = ApiResult<(StatusCode, axum::Json<T>)>;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/me/board", get(board))
        .route("/shifts/{id}/claim", post(claim))
        .route("/shifts/{id}/request", post(request_shift))
        .route("/shift-requests", get(list_requests))
        .route("/shift-requests/{id}/approve", post(approve_request))
        .route("/shift-requests/{id}/decline", post(decline_request))
        .route("/shift-requests/{id}/withdraw", post(withdraw_request))
        .route("/shifts/{id}/drop", post(drop_shift))
        .route("/shift-drops/{id}/take", post(take_drop))
        .route("/shift-drops/{id}/cancel", post(cancel_drop))
        .route("/shift-swaps", get(list_swaps).post(propose_swap))
        .route("/shift-swaps/{id}/accept", post(accept_swap))
        .route("/shift-swaps/{id}/approve", post(approve_swap))
        .route("/shift-swaps/{id}/cancel", post(cancel_swap))
        .route("/shifts/{id}/offer", post(offer_shift))
        .route("/shifts/{id}/offer/accept", post(accept_offer))
        .route("/shifts/{id}/offer/decline", post(decline_offer))
}

async fn board(State(s): State<AppState>, Auth(a): Auth) -> Out<Vec<BoardItem>> {
    Ok(axum::Json(store::my_board(&s.store, &a).await?))
}

async fn claim(State(s): State<AppState>, Auth(a): Auth, Path(id): Path<Uuid>) -> Out<Assignment> {
    Ok(axum::Json(store::claim(&s.store, &a, id).await?))
}

async fn request_shift(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Created<ShiftRequest> {
    Ok((
        StatusCode::CREATED,
        axum::Json(store::request_shift(&s.store, &a, id).await?),
    ))
}

async fn list_requests(
    State(s): State<AppState>,
    Auth(a): Auth,
    Query(f): Query<ShiftRequestFilter>,
) -> Out<Vec<ShiftRequest>> {
    Ok(axum::Json(store::list_requests(&s.store, &a, &f).await?))
}

async fn approve_request(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<Assignment> {
    Ok(axum::Json(store::approve_request(&s.store, &a, id).await?))
}

async fn decline_request(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<ShiftRequest> {
    Ok(axum::Json(store::decline_request(&s.store, &a, id).await?))
}

async fn withdraw_request(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<ShiftRequest> {
    Ok(axum::Json(store::withdraw_request(&s.store, &a, id).await?))
}

async fn drop_shift(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Created<ShiftDrop> {
    Ok((
        StatusCode::CREATED,
        axum::Json(store::drop_shift(&s.store, &a, id).await?),
    ))
}

async fn take_drop(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<Assignment> {
    Ok(axum::Json(store::take_drop(&s.store, &a, id).await?))
}

async fn cancel_drop(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<ShiftDrop> {
    Ok(axum::Json(store::cancel_drop(&s.store, &a, id).await?))
}

async fn propose_swap(
    State(s): State<AppState>,
    Auth(a): Auth,
    Json(i): Json<ShiftSwapInput>,
) -> Created<ShiftSwap> {
    Ok((
        StatusCode::CREATED,
        axum::Json(store::propose_swap(&s.store, &a, i).await?),
    ))
}

async fn list_swaps(
    State(s): State<AppState>,
    Auth(a): Auth,
    Query(f): Query<ShiftSwapFilter>,
) -> Out<Vec<ShiftSwap>> {
    Ok(axum::Json(store::list_swaps(&s.store, &a, &f).await?))
}

async fn accept_swap(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<ShiftSwap> {
    Ok(axum::Json(store::accept_swap(&s.store, &a, id).await?))
}

async fn approve_swap(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<ShiftSwap> {
    Ok(axum::Json(store::approve_swap(&s.store, &a, id).await?))
}

async fn cancel_swap(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<ShiftSwap> {
    Ok(axum::Json(store::cancel_swap(&s.store, &a, id).await?))
}

async fn offer_shift(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    Json(i): Json<OfferInput>,
) -> Out<Vec<Assignment>> {
    Ok(axum::Json(store::offer_shift(&s.store, &a, id, i).await?))
}

async fn accept_offer(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<Assignment> {
    Ok(axum::Json(store::accept_offer(&s.store, &a, id).await?))
}

async fn decline_offer(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<Assignment> {
    Ok(axum::Json(store::decline_offer(&s.store, &a, id).await?))
}

#[cfg(test)]
mod tests {
    use crate::testing::TestApp;
    use hrms_core::auth::AccessRole;
    use serde_json::{Value, json};

    /// Employer, New York location and a Server role. Returns (location id, role id).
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

    /// A published claim shift on 2030-03-10 with the given headcount and fill method.
    async fn published_shift(
        app: &TestApp,
        loc: &str,
        role: &str,
        fill: &str,
        headcount: i32,
    ) -> String {
        let (s, shift) = app
            .post(
                "/api/v1/shifts",
                json!({
                    "location_id": loc,
                    "role_id": role,
                    "starts_at": "2030-03-10T14:00:00Z",
                    "ends_at": "2030-03-10T20:00:00Z",
                    "headcount": headcount,
                    "fill_method": fill
                }),
            )
            .await;
        assert_eq!(s, 201, "{shift}");
        let id = shift["id"].as_str().unwrap().to_string();
        let (s, body) = app
            .post("/api/v1/shifts/publish", json!({ "ids": [id] }))
            .await;
        assert_eq!(s, 200, "{body}");
        id
    }

    /// A user linked to a new worker with a default pay line. Returns (worker id, token).
    async fn worker_with_line(app: &TestApp, worker_type: &str, status: &str) -> (String, String) {
        let state = &app.state.store;
        let (s, emp) = app.get("/api/v1/legal-employers").await;
        assert_eq!(s, 200, "{emp}");
        let employer = emp[0]["id"].as_str().unwrap().to_string();
        let contractor = worker_type == "contractor";
        let (s, w) = app
            .post(
                "/api/v1/workers",
                json!({
                    "legal_first_name": "Ana",
                    "legal_last_name": "Lee",
                    "worker_type": worker_type,
                    "status": "candidate",
                    "legal_employer_id": employer,
                    "flsa_status": if contractor { Value::Null } else { json!("non_exempt") },
                    "contractor_entity": if contractor { json!("individual") } else { Value::Null }
                }),
            )
            .await;
        assert_eq!(s, 201, "{w}");
        let worker_id = w["id"].as_str().unwrap().to_string();
        let (s, ag) = app
            .post(
                &format!("/api/v1/workers/{worker_id}/agreements"),
                json!({ "effective_date": "2020-01-01", "lines": [{ "basis": "hourly", "amount": 2000 }] }),
            )
            .await;
        assert_eq!(s, 201, "{ag}");
        sqlx::query("UPDATE workers SET status = ? WHERE id = ?")
            .bind(status)
            .bind(uuid::Uuid::parse_str(&worker_id).unwrap())
            .execute(&state.pool)
            .await
            .unwrap();
        let token = worker_token(app, &worker_id).await;
        (worker_id, token)
    }

    /// Creates a user linked to the worker and returns a token for it.
    async fn worker_token(app: &TestApp, worker_id: &str) -> String {
        let owner = hrms_store::users::authenticate(&app.state.store, &app.token)
            .await
            .unwrap();
        let u = hrms_store::users::create_user(
            &app.state.store,
            &owner,
            hrms_store::users::NewUser {
                email: format!("{}@test.dev", hrms_core::ids::new_id()),
                display_name: "Worker".into(),
                password: None,
                roles: vec![AccessRole::Employee],
                worker_id: Some(uuid::Uuid::parse_str(worker_id).unwrap()),
            },
        )
        .await
        .unwrap();
        hrms_store::users::create_token(
            &app.state.store,
            &owner,
            u.id,
            "test",
            hrms_core::auth::ActorType::User,
        )
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn board_claim_and_second_claim_over_http() {
        let app = TestApp::new().await;
        let (loc, role) = setup(&app).await;
        let shift = published_shift(&app, &loc, &role, "claim", 1).await;
        let (_, ana) = worker_with_line(&app, "employee", "active").await;
        let (_, bo) = worker_with_line(&app, "employee", "active").await;

        let (status, board) = app.get_as("/api/v1/me/board", &ana).await;
        assert_eq!(status, 200, "{board}");
        assert_eq!(board.as_array().unwrap().len(), 1);
        assert_eq!(board[0]["action"], "claim");
        assert_eq!(board[0]["open_slots"], 1);

        let (status, a) = app
            .post_as(&format!("/api/v1/shifts/{shift}/claim"), &ana, json!({}))
            .await;
        assert_eq!(status, 200, "{a}");
        assert_eq!(a["status"], "assigned");

        let (status, body) = app
            .post_as(&format!("/api/v1/shifts/{shift}/claim"), &bo, json!({}))
            .await;
        assert_eq!(status, 409, "{body}");
        assert_eq!(body["error"]["code"], "conflict");
    }

    #[tokio::test]
    async fn unknown_fields_and_bad_status_filter_are_rejected() {
        let app = TestApp::new().await;
        setup(&app).await;
        let (_, ana) = worker_with_line(&app, "employee", "active").await;
        let (status, body) = app
            .post_as("/api/v1/shift-swaps", &ana, json!({ "my_shift_id": uuid::Uuid::now_v7(), "their_shift_id": uuid::Uuid::now_v7(), "extra": 1 }))
            .await;
        assert_eq!(status, 422, "{body}");
        let (status, body) = app.get_as("/api/v1/shift-requests?status=open", &ana).await;
        assert_eq!(status, 422, "{body}");
    }

    #[tokio::test]
    async fn request_approve_over_http_and_permissions() {
        let app = TestApp::new().await;
        let (loc, role) = setup(&app).await;
        let shift = published_shift(&app, &loc, &role, "request", 1).await;
        let (_, ana) = worker_with_line(&app, "employee", "active").await;
        let manager = app.token_for(&["manager"]).await;

        let (status, req) = app
            .post_as(&format!("/api/v1/shifts/{shift}/request"), &ana, json!({}))
            .await;
        assert_eq!(status, 201, "{req}");
        let req_id = req["id"].as_str().unwrap().to_string();

        // Workers cannot approve; managers see the pending request.
        let (status, _) = app
            .post_as(
                &format!("/api/v1/shift-requests/{req_id}/approve"),
                &ana,
                json!({}),
            )
            .await;
        assert_eq!(status, 403);
        let (status, list) = app
            .get_as("/api/v1/shift-requests?status=pending", &manager)
            .await;
        assert_eq!(status, 200, "{list}");
        assert_eq!(list.as_array().unwrap().len(), 1);

        let (status, a) = app
            .post_as(
                &format!("/api/v1/shift-requests/{req_id}/approve"),
                &manager,
                json!({}),
            )
            .await;
        assert_eq!(status, 200, "{a}");
        assert_eq!(a["status"], "assigned");
    }

    #[tokio::test]
    async fn drop_and_take_over_http() {
        let app = TestApp::new().await;
        let (loc, role) = setup(&app).await;
        let shift = published_shift(&app, &loc, &role, "claim", 1).await;
        let (_, ana) = worker_with_line(&app, "employee", "active").await;
        let (_, bo) = worker_with_line(&app, "employee", "active").await;
        app.post_as(&format!("/api/v1/shifts/{shift}/claim"), &ana, json!({}))
            .await;

        let (status, d) = app
            .post_as(&format!("/api/v1/shifts/{shift}/drop"), &ana, json!({}))
            .await;
        assert_eq!(status, 201, "{d}");
        let drop_id = d["id"].as_str().unwrap().to_string();

        let (status, a) = app
            .post_as(
                &format!("/api/v1/shift-drops/{drop_id}/take"),
                &bo,
                json!({}),
            )
            .await;
        assert_eq!(status, 200, "{a}");
        assert_eq!(a["status"], "assigned");
    }

    #[tokio::test]
    async fn swap_and_contractor_offer_over_http() {
        let app = TestApp::new().await;
        let (loc, role) = setup(&app).await;
        let x = published_shift(&app, &loc, &role, "assign", 1).await;
        let y = published_shift(&app, &loc, &role, "assign", 1).await;
        let manager = app.token_for(&["manager"]).await;
        let (ana_id, ana) = worker_with_line(&app, "employee", "active").await;
        let (bo_id, bo) = worker_with_line(&app, "employee", "active").await;
        for (shift, w) in [(&x, &ana_id), (&y, &bo_id)] {
            let (status, body) = app
                .post(
                    &format!("/api/v1/shifts/{shift}/assign"),
                    json!({ "worker_id": w }),
                )
                .await;
            assert_eq!(status, 200, "{body}");
        }
        let (status, s) = app
            .post_as(
                "/api/v1/shift-swaps",
                &ana,
                json!({ "my_shift_id": x, "their_shift_id": y }),
            )
            .await;
        assert_eq!(status, 201, "{s}");
        let swap = s["id"].as_str().unwrap().to_string();
        let (status, _) = app
            .post_as(
                &format!("/api/v1/shift-swaps/{swap}/accept"),
                &bo,
                json!({}),
            )
            .await;
        assert_eq!(status, 200);
        let (status, done) = app
            .post_as(
                &format!("/api/v1/shift-swaps/{swap}/approve"),
                &manager,
                json!({}),
            )
            .await;
        assert_eq!(status, 200, "{done}");
        assert_eq!(done["status"], "completed");

        // Contractor offer flow on a fresh shift (x is now full with Bo after the swap).
        let z = published_shift(&app, &loc, &role, "assign", 1).await;
        let (cid, cactor) = worker_with_line(&app, "contractor", "active").await;
        let (status, _) = app
            .post_as(
                &format!("/api/v1/shifts/{z}/offer"),
                &manager,
                json!({ "worker_ids": [cid] }),
            )
            .await;
        assert_eq!(status, 200);
        let (status, a) = app
            .post_as(
                &format!("/api/v1/shifts/{z}/offer/accept"),
                &cactor,
                json!({}),
            )
            .await;
        assert_eq!(status, 200, "{a}");
        assert_eq!(a["status"], "assigned");
    }
}
