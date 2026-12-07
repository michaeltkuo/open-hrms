//! Offboarding routes (WP-505). Thin handlers over `hrms_store::offboarding`.
use axum::Router;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use hrms_core::offboarding::*;
use hrms_store::offboarding as store;
use serde::Deserialize;
use uuid::Uuid;

use crate::AppState;
use crate::error::ApiResult;
use crate::extract::{Auth, Json, Path, Query};

type Out<T> = ApiResult<axum::Json<T>>;
type Created<T> = ApiResult<(StatusCode, axum::Json<T>)>;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/workers/{id}/offboarding",
            get(worker_offboardings).post(start),
        )
        .route("/offboarding", get(list))
        .route("/offboarding-tasks/{id}/complete", post(complete_task))
        .route("/offboarding-tasks/{id}/waive", post(waive_task))
        .route("/offboardings/{id}/cancel", post(cancel))
        .route("/me/offboarding", get(my_offboarding))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListQuery {
    status: Option<OffboardingStatus>,
}

async fn start(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    Json(i): Json<NewOffboarding>,
) -> Created<OffboardingDetail> {
    Ok((
        StatusCode::CREATED,
        axum::Json(store::start_offboarding(&s.store, &a, id, i).await?),
    ))
}

async fn worker_offboardings(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<Vec<OffboardingDetail>> {
    Ok(axum::Json(
        store::get_worker_offboardings(&s.store, &a, id).await?,
    ))
}

async fn list(
    State(s): State<AppState>,
    Auth(a): Auth,
    Query(q): Query<ListQuery>,
) -> Out<Vec<Offboarding>> {
    Ok(axum::Json(
        store::list_offboardings(&s.store, &a, q.status).await?,
    ))
}

async fn complete_task(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<OffboardingTask> {
    Ok(axum::Json(store::complete_task(&s.store, &a, id).await?))
}

async fn waive_task(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    Json(i): Json<WaiveTask>,
) -> Out<OffboardingTask> {
    Ok(axum::Json(store::waive_task(&s.store, &a, id, i).await?))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CancelBody {
    reason: String,
}

async fn cancel(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    Json(body): Json<CancelBody>,
) -> Out<OffboardingDetail> {
    Ok(axum::Json(
        store::cancel_offboarding(&s.store, &a, id, body.reason).await?,
    ))
}

async fn my_offboarding(State(s): State<AppState>, Auth(a): Auth) -> Out<Vec<WorkerOffboarding>> {
    Ok(axum::Json(store::my_offboardings(&s.store, &a).await?))
}

#[cfg(test)]
mod tests {
    use crate::testing::TestApp;
    use serde_json::{Value, json};

    async fn hire(app: &TestApp, state: &str) -> String {
        let (s, e) = app
            .post(
                "/api/v1/legal-employers",
                json!({
                    "name": format!("Studio {}", hrms_core::ids::new_id()), "ein": null,
                    "address": { "line1": "1 Main St", "city": "Orlando", "state": state, "postal_code": "32801" }
                }),
            )
            .await;
        assert_eq!(s, 201, "{e}");
        let (s, w) = app
            .post(
                "/api/v1/workers",
                json!({
                    "legal_first_name": "Ada", "legal_last_name": "Lovelace",
                    "worker_type": "employee", "status": "candidate",
                    "legal_employer_id": e["id"], "flsa_status": "non_exempt"
                }),
            )
            .await;
        assert_eq!(s, 201, "{w}");
        let id = w["id"].as_str().unwrap().to_string();
        // Activate the worker directly, as the other route tests do.
        let pool = &app.state.store.pool;
        sqlx::query("UPDATE workers SET status = 'active' WHERE id = ?")
            .bind(uuid::Uuid::parse_str(&id).unwrap())
            .execute(pool)
            .await
            .unwrap();
        id
    }

    fn start_body() -> Value {
        json!({ "separation": "voluntary", "reason": "Relocating", "last_day": "2026-03-10", "notice_date": "2026-02-20" })
    }

    #[tokio::test]
    async fn start_list_complete_over_http() {
        let app = TestApp::new().await;
        let w = hire(&app, "GA").await;

        let (s, body) = app
            .post(&format!("/api/v1/workers/{w}/offboarding"), start_body())
            .await;
        assert_eq!(s, 201, "{body}");
        assert_eq!(body["status"], "open");
        let tasks = body["tasks"].as_array().unwrap();
        let dol = tasks
            .iter()
            .find(|t| t["key"] == "separation_notice")
            .expect("GA employee has DOL-800");
        assert_eq!(dol["title"], "Georgia separation notice (DOL-800)");
        let task_id = tasks
            .iter()
            .find(|t| t["key"] == "final_timesheet")
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();

        let (s, body) = app
            .post(&format!("/api/v1/workers/{w}/offboarding"), start_body())
            .await;
        assert_eq!(s, 409, "{body}");

        let (s, body) = app.get(&format!("/api/v1/workers/{w}/offboarding")).await;
        assert_eq!(s, 200);
        assert_eq!(body.as_array().unwrap().len(), 1);

        let (s, body) = app.get("/api/v1/offboarding?status=open").await;
        assert_eq!(s, 200);
        assert_eq!(body.as_array().unwrap().len(), 1);
        let (s, _) = app.get("/api/v1/offboarding?status=retired").await;
        assert_eq!(s, 422);

        let (s, body) = app
            .post(
                &format!("/api/v1/offboarding-tasks/{task_id}/complete"),
                json!({}),
            )
            .await;
        assert_eq!(s, 200, "{body}");
        assert_eq!(body["status"], "done");
    }

    #[tokio::test]
    async fn waive_requires_note_and_worker_sees_own_tasks() {
        let app = TestApp::new().await;
        let w = hire(&app, "FL").await;
        let (_, body) = app
            .post(&format!("/api/v1/workers/{w}/offboarding"), start_body())
            .await;
        let exit = body["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["key"] == "exit_interview")
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();

        let (s, body) = app
            .post(
                &format!("/api/v1/offboarding-tasks/{exit}/waive"),
                json!({ "note": "" }),
            )
            .await;
        assert_eq!(s, 422, "{body}");
        let (s, body) = app
            .post(
                &format!("/api/v1/offboarding-tasks/{exit}/waive"),
                json!({ "note": "Declined", "extra": 1 }),
            )
            .await;
        assert_eq!(s, 422, "{body}");
        let (s, body) = app
            .post(
                &format!("/api/v1/offboarding-tasks/{exit}/waive"),
                json!({ "note": "Declined" }),
            )
            .await;
        assert_eq!(s, 200, "{body}");
        assert_eq!(body["status"], "waived");

        // A contractor-side worker token sees only worker-assigned tasks through /me.
        let token = app.token_for(&["employee"]).await;
        let (s, body) = app.get_as("/api/v1/me/offboarding", &token).await;
        assert_eq!(s, 200);
        assert!(body.as_array().unwrap().is_empty());

        let (s, _) = app
            .request(
                axum::http::Method::GET,
                &format!("/api/v1/workers/{w}/offboarding"),
                &token,
                None,
            )
            .await;
        assert_eq!(s, 403);
    }

    #[tokio::test]
    async fn cancel_over_http() {
        let app = TestApp::new().await;
        let w = hire(&app, "FL").await;
        let (s, body) = app
            .post(&format!("/api/v1/workers/{w}/offboarding"), start_body())
            .await;
        assert_eq!(s, 201, "{body}");
        let id = body["id"].as_str().unwrap().to_string();
        let path = format!("/api/v1/offboardings/{id}/cancel");

        let (s, body) = app.post(&path, json!({ "reason": "  " })).await;
        assert_eq!(s, 422, "{body}");
        let (s, body) = app
            .post(&path, json!({ "reason": "Rescinded", "extra": 1 }))
            .await;
        assert_eq!(s, 422, "{body}");

        let manager = app.token_for(&["manager"]).await;
        let (s, body) = app
            .request(
                axum::http::Method::POST,
                &path,
                &manager,
                Some(json!({ "reason": "Rescinded" })),
            )
            .await;
        assert_eq!(s, 403, "{body}");

        let (s, body) = app.post(&path, json!({ "reason": "Rescinded" })).await;
        assert_eq!(s, 200, "{body}");
        assert_eq!(body["status"], "cancelled");
        let waived = body["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|t| t["status"] == "waived")
            .count();
        assert!(waived > 0);

        let (s, body) = app.post(&path, json!({ "reason": "Again" })).await;
        assert_eq!(s, 409, "{body}");
        let (s, body) = app.get("/api/v1/offboarding?status=cancelled").await;
        assert_eq!(s, 200);
        assert_eq!(body.as_array().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn unknown_fields_and_bad_ids_are_rejected() {
        let app = TestApp::new().await;
        let w = hire(&app, "FL").await;
        let mut body = start_body();
        body["bogus"] = json!(true);
        let (s, _) = app
            .post(&format!("/api/v1/workers/{w}/offboarding"), body)
            .await;
        assert_eq!(s, 422);
        let (s, _) = app
            .post("/api/v1/offboarding-tasks/not-a-uuid/complete", json!({}))
            .await;
        assert_eq!(s, 422);
    }

    #[tokio::test]
    async fn requires_authentication() {
        let app = TestApp::new().await;
        let (s, _) = app.get_as("/api/v1/offboarding", "hrms_bad").await;
        assert_eq!(s, 401);
    }
}
