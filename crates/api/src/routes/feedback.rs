//! Feedback notes, one-on-ones, goals and goal check-ins (WP-501). Thin handlers over
//! `hrms_store::feedback`; rules and visibility live there.
use axum::Router;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, patch};
use hrms_core::feedback::*;
use hrms_store::feedback as store;
use uuid::Uuid;

use crate::AppState;
use crate::error::ApiResult;
use crate::extract::{Auth, Json, Path};

type Out<T> = ApiResult<axum::Json<T>>;
type Created<T> = ApiResult<(StatusCode, axum::Json<T>)>;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/workers/{id}/feedback", get(list_notes).post(create_note))
        .route("/feedback/{id}", patch(update_note))
        .route(
            "/workers/{id}/one-on-ones",
            get(list_one_on_ones).post(create_one_on_one),
        )
        .route("/one-on-ones/{id}", patch(update_one_on_one))
        .route("/workers/{id}/goals", get(list_goals).post(create_goal))
        .route("/goals/{id}", patch(update_goal))
        .route(
            "/goals/{id}/check-ins",
            get(list_check_ins).post(add_check_in),
        )
        .route("/me/feedback", get(my_feedback))
}

async fn list_notes(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<Vec<FeedbackNote>> {
    Ok(axum::Json(
        store::list_feedback_notes(&s.store, &a, id).await?,
    ))
}
async fn create_note(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    Json(i): Json<NewFeedbackNote>,
) -> Created<FeedbackNote> {
    Ok((
        StatusCode::CREATED,
        axum::Json(store::create_feedback_note(&s.store, &a, id, i).await?),
    ))
}
async fn update_note(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    Json(i): Json<UpdateFeedbackNote>,
) -> Out<FeedbackNote> {
    Ok(axum::Json(
        store::update_feedback_note(&s.store, &a, id, i).await?,
    ))
}

async fn list_one_on_ones(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<Vec<OneOnOne>> {
    Ok(axum::Json(store::list_one_on_ones(&s.store, &a, id).await?))
}
async fn create_one_on_one(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    Json(i): Json<NewOneOnOne>,
) -> Created<OneOnOne> {
    Ok((
        StatusCode::CREATED,
        axum::Json(store::create_one_on_one(&s.store, &a, id, i).await?),
    ))
}
async fn update_one_on_one(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    Json(i): Json<UpdateOneOnOne>,
) -> Out<OneOnOne> {
    Ok(axum::Json(
        store::update_one_on_one(&s.store, &a, id, i).await?,
    ))
}

async fn list_goals(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<Vec<Goal>> {
    Ok(axum::Json(store::list_goals(&s.store, &a, id).await?))
}
async fn create_goal(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    Json(i): Json<NewGoal>,
) -> Created<Goal> {
    Ok((
        StatusCode::CREATED,
        axum::Json(store::create_goal(&s.store, &a, id, i).await?),
    ))
}
async fn update_goal(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    Json(i): Json<UpdateGoal>,
) -> Out<Goal> {
    Ok(axum::Json(store::update_goal(&s.store, &a, id, i).await?))
}
async fn list_check_ins(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<Vec<GoalCheckIn>> {
    Ok(axum::Json(
        store::list_goal_check_ins(&s.store, &a, id).await?,
    ))
}
async fn add_check_in(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    Json(i): Json<NewGoalCheckIn>,
) -> Created<GoalCheckIn> {
    Ok((
        StatusCode::CREATED,
        axum::Json(store::add_goal_check_in(&s.store, &a, id, i).await?),
    ))
}

async fn my_feedback(State(s): State<AppState>, Auth(a): Auth) -> Out<MyFeedback> {
    Ok(axum::Json(store::my_feedback(&s.store, &a).await?))
}

#[cfg(test)]
mod tests {

    /// A manager with no linked worker, scoped (over HTTP) to the legal employer of `worker`.
    async fn scoped_manager(app: &TestApp, worker: &str) -> String {
        let (s, w) = app.get(&format!("/api/v1/workers/{worker}")).await;
        assert_eq!(s, 200, "{w}");
        let employer = w["legal_employer_id"].as_str().unwrap();
        let (s, u) = app
            .post(
                "/api/v1/users",
                serde_json::json!({ "email": format!("{}@test.dev", hrms_core::ids::new_id()), "display_name": "M", "roles": ["manager"] }),
            )
            .await;
        assert_eq!(s, 201, "{u}");
        let user_id = u["id"].as_str().unwrap();
        let (s, b) = app
            .post(
                &format!("/api/v1/users/{user_id}/scopes"),
                serde_json::json!({ "kind": "legal_employer", "ref_id": employer }),
            )
            .await;
        assert_eq!(s, 201, "{b}");
        let (s, t) = app
            .post(
                "/api/v1/tokens",
                serde_json::json!({ "user_id": user_id, "name": "t", "actor_type": "user" }),
            )
            .await;
        assert_eq!(s, 201, "{t}");
        t["token"].as_str().unwrap().to_string()
    }
    use crate::testing::TestApp;
    use chrono::{Duration, Utc};
    use hrms_core::ids::new_id;
    use hrms_core::organization::{Address, NewLegalEmployer};
    use hrms_core::workers::{FlsaStatus, NewWorker, WorkerStatus, WorkerType};
    use serde_json::json;

    /// An employee record created through the store, returned as its id string.
    async fn employee(app: &TestApp) -> String {
        let store = &app.state.store;
        let owner = hrms_store::users::authenticate(store, &app.token)
            .await
            .unwrap();
        let employer = hrms_store::organization::create_legal_employer(
            store,
            &owner,
            NewLegalEmployer {
                name: format!("Studio {}", new_id()),
                ein: None,
                address: Address {
                    line1: "1 Main St".into(),
                    line2: None,
                    city: "Orlando".into(),
                    state: "FL".into(),
                    postal_code: "32801".into(),
                },
            },
        )
        .await
        .unwrap();
        let w = hrms_store::workers::create_worker(
            store,
            &owner,
            NewWorker {
                legal_first_name: "Ana".into(),
                legal_middle_name: None,
                legal_last_name: "Lee".into(),
                preferred_name: None,
                email: Some(format!("{}@test.dev", new_id())),
                phone: None,
                address: None,
                custom_fields: Default::default(),
                worker_type: WorkerType::Employee,
                status: WorkerStatus::Candidate,
                legal_employer_id: employer.id,
                home_location_id: None,
                department_id: None,
                manager_id: None,
                flsa_status: Some(FlsaStatus::NonExempt),
                contractor_entity: None,
                business_name: None,
                start_date: None,
                end_date: None,
            },
        )
        .await
        .unwrap();
        w.id.to_string()
    }

    /// Moves a note's creation time back so the 24-hour edit window has closed.
    async fn age_note(app: &TestApp, id: &str) {
        sqlx::query("UPDATE feedback_notes SET created_at = ? WHERE id = ?")
            .bind(Utc::now() - Duration::hours(25))
            .bind(uuid::Uuid::parse_str(id).unwrap())
            .execute(&app.state.store.pool)
            .await
            .unwrap();
        // Ids are BLOB columns: the update must match a row, or the test would pass for the wrong reason.
        let aged: (i64,) =
            sqlx::query_as("SELECT COUNT(*) FROM feedback_notes WHERE id = ? AND created_at < ?")
                .bind(uuid::Uuid::parse_str(id).unwrap())
                .bind(Utc::now() - Duration::hours(24))
                .fetch_one(&app.state.store.pool)
                .await
                .unwrap();
        assert_eq!(aged.0, 1, "the note was not aged");
    }

    #[tokio::test]
    async fn notes_crud_over_http() {
        let app = TestApp::new().await;
        let w = employee(&app).await;
        let (status, body) = app
            .post(
                &format!("/api/v1/workers/{w}/feedback"),
                json!({"kind": "praise", "visibility": "shared", "body": "Great demo"}),
            )
            .await;
        assert_eq!(status, 201, "{body}");
        let id = body["id"].as_str().unwrap().to_string();
        assert_eq!(body["kind"], "praise");

        let (status, body) = app
            .post(
                &format!("/api/v1/workers/{w}/feedback"),
                json!({"kind": "praise", "visibility": "shared", "body": "x", "salary": 1}),
            )
            .await;
        assert_eq!(status, 422, "{body}");
        assert_eq!(body["error"]["code"], "validation");

        let (status, body) = app.get(&format!("/api/v1/workers/{w}/feedback")).await;
        assert_eq!(status, 200);
        assert_eq!(body.as_array().unwrap().len(), 1);

        let (status, body) = app
            .patch(
                &format!("/api/v1/feedback/{id}"),
                json!({"body": "Great demo, thanks"}),
            )
            .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["body"], "Great demo, thanks");
    }

    #[tokio::test]
    async fn managers_write_employees_cannot_read_and_edit_window_is_409() {
        let app = TestApp::new().await;
        let w = employee(&app).await;
        let manager = scoped_manager(&app, &w).await;
        let (status, body) = app
            .post_as(
                &format!("/api/v1/workers/{w}/feedback"),
                &manager,
                json!({"kind": "coaching", "visibility": "private", "body": "Be on time"}),
            )
            .await;
        assert_eq!(status, 201, "{body}");
        let id = body["id"].as_str().unwrap().to_string();

        let employee_token = app.token_for(&["employee"]).await;
        let (status, _) = app
            .get_as(&format!("/api/v1/workers/{w}/feedback"), &employee_token)
            .await;
        assert_eq!(status, 403);

        age_note(&app, &id).await;
        let (status, body) = app
            .request(
                axum::http::Method::PATCH,
                &format!("/api/v1/feedback/{id}"),
                &manager,
                Some(json!({"body": "Too late"})),
            )
            .await;
        assert_eq!(status, 409, "{body}");
    }

    #[tokio::test]
    async fn one_on_ones_goals_and_me_over_http() {
        let app = TestApp::new().await;
        let w = employee(&app).await;

        let (status, body) = app
            .post(
                &format!("/api/v1/workers/{w}/one-on-ones"),
                json!({"held_on": "2026-02-03", "notes": "Growth", "shared": true,
                       "action_items": [{"text": "Shadow a shift", "owner": "worker"}]}),
            )
            .await;
        assert_eq!(status, 201, "{body}");
        let o = body["id"].as_str().unwrap().to_string();
        let (status, body) = app
            .patch(
                &format!("/api/v1/one-on-ones/{o}"),
                json!({"next_on": null}),
            )
            .await;
        assert_eq!(status, 200, "{body}");
        assert!(body["next_on"].is_null());

        let (status, body) = app
            .post(
                &format!("/api/v1/workers/{w}/goals"),
                json!({"title": "Close two deals", "description": "  Q1  "}),
            )
            .await;
        assert_eq!(status, 201, "{body}");
        let g = body["id"].as_str().unwrap().to_string();
        assert_eq!(body["status"], "active");

        let (status, body) = app
            .post(
                &format!("/api/v1/goals/{g}/check-ins"),
                json!({"note": "One closed", "progress_percent": 150}),
            )
            .await;
        assert_eq!(status, 422, "{body}");
        let (status, body) = app
            .post(
                &format!("/api/v1/goals/{g}/check-ins"),
                json!({"note": "One closed", "progress_percent": 50}),
            )
            .await;
        assert_eq!(status, 201, "{body}");

        let (status, body) = app
            .patch(&format!("/api/v1/goals/{g}"), json!({"status": "achieved"}))
            .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["status"], "achieved");

        let (status, body) = app.get("/api/v1/me/feedback").await;
        assert_eq!(status, 200);
        assert!(body["notes"].as_array().unwrap().is_empty());
        assert!(body["one_on_ones"].as_array().unwrap().is_empty());
        assert!(body["goals"].as_array().unwrap().is_empty());

        let employee_token = app.token_for(&["employee"]).await;
        let (status, _) = app
            .get_as(&format!("/api/v1/workers/{w}/goals"), &employee_token)
            .await;
        assert_eq!(status, 403);
    }
}
