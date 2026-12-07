//! Contractor work logs (WP-308). Thin handlers over `hrms_store::work_logs`.
use axum::Router;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use hrms_core::Error;
use hrms_core::FieldError;
use hrms_core::work_logs::*;
use hrms_store::work_logs as store;
use uuid::Uuid;

use crate::AppState;
use crate::error::{ApiError, ApiResult};
use crate::extract::{Auth, Json};

type Out<T> = ApiResult<axum::Json<T>>;
type Created<T> = ApiResult<(StatusCode, axum::Json<T>)>;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/work-logs", get(list_logs).post(submit_log))
        .route("/work-logs/{id}", get(get_log).patch(update_log))
        .route("/work-logs/{id}/approve", post(approve_log))
        .route("/work-logs/{id}/reject", post(reject_log))
        .route("/me/work-logs", get(my_logs))
}

/// Reads the query string, or answers with the standard validation shape.
fn filter(q: Result<Query<WorkLogFilter>, QueryRejection>) -> ApiResult<WorkLogFilter> {
    let Query(f) = q.map_err(|e| {
        ApiError(Error::Validation(vec![FieldError::new(
            "_query",
            e.body_text(),
        )]))
    })?;
    Ok(f)
}

async fn list_logs(
    State(s): State<AppState>,
    Auth(a): Auth,
    q: Result<Query<WorkLogFilter>, QueryRejection>,
) -> Out<Vec<WorkLog>> {
    let f = filter(q)?;
    Ok(axum::Json(store::list_work_logs(&s.store, &a, &f).await?))
}

async fn my_logs(
    State(s): State<AppState>,
    Auth(a): Auth,
    q: Result<Query<WorkLogFilter>, QueryRejection>,
) -> Out<Vec<WorkLog>> {
    let f = filter(q)?;
    Ok(axum::Json(
        store::list_my_work_logs(&s.store, &a, &f).await?,
    ))
}

async fn submit_log(
    State(s): State<AppState>,
    Auth(a): Auth,
    Json(i): Json<NewWorkLog>,
) -> Created<WorkLog> {
    Ok((
        StatusCode::CREATED,
        axum::Json(store::submit_work_log(&s.store, &a, i).await?),
    ))
}

async fn get_log(State(s): State<AppState>, Auth(a): Auth, Path(id): Path<Uuid>) -> Out<WorkLog> {
    Ok(axum::Json(store::get_work_log(&s.store, &a, id).await?))
}

async fn update_log(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    Json(i): Json<UpdateWorkLog>,
) -> Out<WorkLog> {
    Ok(axum::Json(
        store::update_work_log(&s.store, &a, id, i).await?,
    ))
}

async fn approve_log(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    Json(i): Json<WorkLogDecision>,
) -> Out<WorkLog> {
    Ok(axum::Json(
        store::approve_work_log(&s.store, &a, id, i).await?,
    ))
}

async fn reject_log(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    Json(i): Json<WorkLogDecision>,
) -> Out<WorkLog> {
    Ok(axum::Json(
        store::reject_work_log(&s.store, &a, id, i).await?,
    ))
}

#[cfg(test)]
mod tests {
    use crate::testing::TestApp;
    use serde_json::{Value, json};

    fn employer_body() -> Value {
        json!({
            "name": "Studio LLC", "ein": "12-3456789",
            "address": { "line1": "1 Main St", "city": "Orlando", "state": "FL", "postal_code": "32801" }
        })
    }

    async fn employer(app: &TestApp) -> String {
        let (s, b) = app.post("/api/v1/legal-employers", employer_body()).await;
        assert_eq!(s, 201, "{b}");
        b["id"].as_str().unwrap().to_string()
    }

    /// Creates a worker of the given type through the API and returns its id.
    async fn worker(app: &TestApp, employer_id: &str, worker_type: &str, email: &str) -> String {
        let body = if worker_type == "contractor" {
            json!({
                "legal_first_name": "Grace", "legal_last_name": "Hopper", "email": email,
                "worker_type": "contractor", "contractor_entity": "individual",
                "legal_employer_id": employer_id
            })
        } else {
            json!({
                "legal_first_name": "Ada", "legal_last_name": "Lovelace", "email": email,
                "worker_type": "employee", "legal_employer_id": employer_id,
                "flsa_status": "non_exempt"
            })
        };
        let (s, b) = app.post("/api/v1/workers", body).await;
        assert_eq!(s, 201, "{b}");
        b["id"].as_str().unwrap().to_string()
    }

    /// A user linked to `worker_id` with the given access roles; returns its token.
    async fn token_for_worker(app: &TestApp, worker_id: &str, roles: &[&str]) -> String {
        let email = format!("{}@test.dev", hrms_core::ids::new_id());
        let (s, u) = app
            .post(
                "/api/v1/users",
                json!({ "email": email, "display_name": "U", "roles": roles, "worker_id": worker_id }),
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
    }

    fn yesterday() -> String {
        (chrono::Utc::now().date_naive() - chrono::Duration::days(1)).to_string()
    }

    fn body_for(worker_id: &str) -> Value {
        json!({
            "worker_id": worker_id,
            "work_date": yesterday(),
            "description": "Mural install",
            "minutes": 240
        })
    }

    #[tokio::test]
    async fn employee_cannot_have_work_logs_422() {
        let app = TestApp::new().await;
        let e = employer(&app).await;
        let emp = worker(&app, &e, "employee", "ada@example.com").await;
        let (status, body) = app.post("/api/v1/work-logs", body_for(&emp)).await;
        assert_eq!(status, 422, "{body}");
        assert_eq!(body["error"]["code"], "validation");
        assert_eq!(body["error"]["fields"][0]["field"], "worker_id");
    }

    #[tokio::test]
    async fn future_date_is_422() {
        let app = TestApp::new().await;
        let e = employer(&app).await;
        let c = worker(&app, &e, "contractor", "grace@example.com").await;
        let tomorrow = (chrono::Utc::now().date_naive() + chrono::Duration::days(2)).to_string();
        let (status, body) = app
            .post(
                "/api/v1/work-logs",
                json!({ "worker_id": c, "work_date": tomorrow, "description": "x", "minutes": 60 }),
            )
            .await;
        assert_eq!(status, 422, "{body}");
        assert_eq!(body["error"]["fields"][0]["field"], "work_date");
    }

    #[tokio::test]
    async fn contractor_submits_manager_approves_then_edit_is_409() {
        let app = TestApp::new().await;
        let e = employer(&app).await;
        let c = worker(&app, &e, "contractor", "grace@example.com").await;
        let token = token_for_worker(&app, &c, &["contractor"]).await;

        let (status, log) = app.post_as("/api/v1/work-logs", &token, body_for(&c)).await;
        assert_eq!(status, 201, "{log}");
        assert_eq!(log["status"], "submitted");
        let id = log["id"].as_str().unwrap().to_string();

        let (status, body) = app
            .patch(
                &format!("/api/v1/work-logs/{id}"),
                json!({ "minutes": 300 }),
            )
            .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["minutes"], 300);

        let (status, body) = app
            .post(&format!("/api/v1/work-logs/{id}/approve"), json!({}))
            .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["status"], "approved");

        let (status, body) = app
            .patch(&format!("/api/v1/work-logs/{id}"), json!({ "minutes": 60 }))
            .await;
        assert_eq!(status, 409, "{body}");
        assert_eq!(body["error"]["code"], "conflict");
    }

    #[tokio::test]
    async fn reject_needs_note_then_succeeds() {
        let app = TestApp::new().await;
        let e = employer(&app).await;
        let c = worker(&app, &e, "contractor", "grace@example.com").await;
        let (_, log) = app.post("/api/v1/work-logs", body_for(&c)).await;
        let id = log["id"].as_str().unwrap().to_string();

        let (status, body) = app
            .post(&format!("/api/v1/work-logs/{id}/reject"), json!({}))
            .await;
        assert_eq!(status, 422, "{body}");
        assert_eq!(body["error"]["fields"][0]["field"], "note");

        let (status, body) = app
            .post(
                &format!("/api/v1/work-logs/{id}/reject"),
                json!({ "note": "Duplicate of Tuesday" }),
            )
            .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["status"], "rejected");
        assert_eq!(body["decision_note"], "Duplicate of Tuesday");
    }

    #[tokio::test]
    async fn self_sees_own_logs_only() {
        let app = TestApp::new().await;
        let e = employer(&app).await;
        let c1 = worker(&app, &e, "contractor", "grace@example.com").await;
        let c2 = worker(&app, &e, "contractor", "joan@example.com").await;
        let t1 = token_for_worker(&app, &c1, &["contractor"]).await;
        let t2 = token_for_worker(&app, &c2, &["contractor"]).await;
        let (_, mine) = app.post_as("/api/v1/work-logs", &t1, body_for(&c1)).await;
        let (_, theirs) = app.post_as("/api/v1/work-logs", &t2, body_for(&c2)).await;
        let mine_id = mine["id"].as_str().unwrap().to_string();
        let theirs_id = theirs["id"].as_str().unwrap().to_string();

        let (status, list) = app.get_as("/api/v1/me/work-logs", &t1).await;
        assert_eq!(status, 200, "{list}");
        assert_eq!(list.as_array().unwrap().len(), 1);
        assert_eq!(list[0]["id"], mine_id.as_str());

        let (status, body) = app
            .get_as(&format!("/api/v1/work-logs/{theirs_id}"), &t1)
            .await;
        assert_eq!(status, 403, "{body}");

        let (status, body) = app
            .get_as(&format!("/api/v1/work-logs?worker_id={c2}"), &t1)
            .await;
        assert_eq!(status, 403, "{body}");

        let (status, body) = app
            .get_as(&format!("/api/v1/work-logs/{mine_id}"), &t1)
            .await;
        assert_eq!(status, 200, "{body}");
    }

    #[tokio::test]
    async fn owner_lists_with_filters_and_bad_query_is_422() {
        let app = TestApp::new().await;
        let e = employer(&app).await;
        let c = worker(&app, &e, "contractor", "grace@example.com").await;
        let (_, log) = app.post("/api/v1/work-logs", body_for(&c)).await;
        let id = log["id"].as_str().unwrap().to_string();
        app.post(&format!("/api/v1/work-logs/{id}/approve"), json!({}))
            .await;

        let (status, list) = app
            .get(&format!("/api/v1/work-logs?worker_id={c}&status=approved"))
            .await;
        assert_eq!(status, 200, "{list}");
        assert_eq!(list.as_array().unwrap().len(), 1);

        let (status, list) = app.get("/api/v1/work-logs?status=pending").await;
        assert_eq!(status, 422, "{list}");
    }

    #[tokio::test]
    async fn unknown_log_is_404_and_bad_token_is_401() {
        let app = TestApp::new().await;
        let (status, _) = app
            .get(&format!("/api/v1/work-logs/{}", hrms_core::ids::new_id()))
            .await;
        assert_eq!(status, 404);
        let (status, _) = app.get_as("/api/v1/work-logs", "hrms_bad").await;
        assert_eq!(status, 401);
    }
}
