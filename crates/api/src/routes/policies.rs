//! Policies and acknowledgements (v0.2 WP-212). Thin handlers over `hrms_store::policies`.
use axum::Router;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use hrms_core::policies::*;
use hrms_store::policies as store;
use uuid::Uuid;

use crate::AppState;
use crate::client_info::ClientInfo;
use crate::error::ApiResult;
use crate::extract::{Auth, Json, Path};

type Out<T> = ApiResult<axum::Json<T>>;
type Created<T> = ApiResult<(StatusCode, axum::Json<T>)>;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/policies", get(list_policies).post(create_policy))
        .route("/policies/{id}", get(get_policy).patch(update_policy))
        .route("/policies/{id}/publish", post(publish_policy))
        .route("/policies/{id}/archive", post(archive_policy))
        .route(
            "/policies/{id}/acknowledgements",
            get(acknowledgement_status),
        )
        .route("/policies/{id}/acknowledge", post(acknowledge))
        .route("/me/policies", get(my_policies))
}

async fn list_policies(State(s): State<AppState>, Auth(a): Auth) -> Out<Vec<Policy>> {
    Ok(axum::Json(store::list_policies(&s.store, &a).await?))
}
async fn create_policy(
    State(s): State<AppState>,
    Auth(a): Auth,
    Json(i): Json<NewPolicy>,
) -> Created<Policy> {
    Ok((
        StatusCode::CREATED,
        axum::Json(store::create_policy(&s.store, &a, i).await?),
    ))
}
async fn get_policy(State(s): State<AppState>, Auth(a): Auth, Path(id): Path<Uuid>) -> Out<Policy> {
    Ok(axum::Json(store::get_policy(&s.store, &a, id).await?))
}
async fn update_policy(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    Json(i): Json<UpdatePolicy>,
) -> Out<Policy> {
    Ok(axum::Json(store::update_policy(&s.store, &a, id, i).await?))
}
async fn publish_policy(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<Policy> {
    Ok(axum::Json(store::publish_policy(&s.store, &a, id).await?))
}
async fn archive_policy(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<Policy> {
    Ok(axum::Json(store::archive_policy(&s.store, &a, id).await?))
}
async fn acknowledgement_status(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<Vec<AcknowledgementStatus>> {
    Ok(axum::Json(
        store::acknowledgement_status(&s.store, &a, id).await?,
    ))
}
async fn my_policies(State(s): State<AppState>, Auth(a): Auth) -> Out<Vec<MyPolicy>> {
    Ok(axum::Json(store::my_policies(&s.store, &a).await?))
}
async fn acknowledge(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    client: ClientInfo,
    Json(i): Json<AcknowledgeInput>,
) -> Created<PolicyAcknowledgement> {
    Ok((
        StatusCode::CREATED,
        axum::Json(store::acknowledge(&s.store, &a, id, i, (client.ip, client.user_agent)).await?),
    ))
}

#[cfg(test)]
mod tests {
    use crate::testing::TestApp;
    use serde_json::{Value, json};

    /// An employer, a location, and a worker (employee or contractor). Returns the worker id.
    async fn worker(app: &TestApp, worker_type: &str, first: &str, last: &str) -> String {
        let (s, e) = app
            .post(
                "/api/v1/legal-employers",
                json!({
                    "name": format!("Studio LLC {}", hrms_core::ids::new_id()),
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
        let mut body = json!({
            "legal_first_name": first, "legal_last_name": last,
            "worker_type": worker_type, "legal_employer_id": e["id"],
            "home_location_id": l["id"]
        });
        if worker_type == "employee" {
            body["flsa_status"] = json!("non_exempt");
        } else {
            body["contractor_entity"] = json!("individual");
        }
        let (s, w) = app.post("/api/v1/workers", body).await;
        assert_eq!(s, 201, "{w}");
        w["id"].as_str().unwrap().to_string()
    }

    /// A person signed in as the given worker. Returns their token.
    async fn worker_token(app: &TestApp, worker_id: &str, role: &str) -> String {
        let email = format!("{}@test.dev", hrms_core::ids::new_id());
        let (s, u) = app
            .post(
                "/api/v1/users",
                json!({ "email": email, "display_name": "W", "roles": [role], "worker_id": worker_id }),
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

    async fn draft(app: &TestApp, body: Value) -> String {
        let (s, p) = app.post("/api/v1/policies", body).await;
        assert_eq!(s, 201, "{p}");
        p["id"].as_str().unwrap().to_string()
    }

    fn employee_policy(requires_signature: bool) -> Value {
        json!({
            "title": "Remote work", "body": "Work from anywhere.",
            "worker_types": ["employee"], "requires_signature": requires_signature
        })
    }

    #[tokio::test]
    async fn create_list_get_update_over_http() {
        let app = TestApp::new().await;
        let (s, p) = app.post("/api/v1/policies", employee_policy(false)).await;
        assert_eq!(s, 201, "{p}");
        assert_eq!(p["status"], "draft");
        assert_eq!(p["version"], 0);
        let id = p["id"].as_str().unwrap().to_string();

        let (s, body) = app
            .patch(
                &format!("/api/v1/policies/{id}"),
                json!({ "title": "Remote work v2" }),
            )
            .await;
        assert_eq!(s, 200, "{body}");
        assert_eq!(body["title"], "Remote work v2");

        let (s, body) = app.get(&format!("/api/v1/policies/{id}")).await;
        assert_eq!(s, 200);
        assert_eq!(body["title"], "Remote work v2");

        let (s, body) = app.get("/api/v1/policies").await;
        assert_eq!(s, 200);
        assert_eq!(body.as_array().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn bad_input_is_422_with_standard_shape() {
        let app = TestApp::new().await;
        let (s, body) = app
            .post(
                "/api/v1/policies",
                json!({ "title": "", "body": "x", "worker_types": [] }),
            )
            .await;
        assert_eq!(s, 422);
        assert_eq!(body["error"]["code"], "validation");

        let (s, body) = app
            .post(
                "/api/v1/policies",
                json!({ "title": "T", "body": "x", "worker_types": ["employee"], "salary": 1 }),
            )
            .await;
        assert_eq!(s, 422, "{body}");

        let (s, _) = app.get_as("/api/v1/policies", "hrms_bad").await;
        assert_eq!(s, 401);
    }

    #[tokio::test]
    async fn publish_acknowledge_and_conflicts_over_http() {
        let app = TestApp::new().await;
        let employee = worker(&app, "employee", "Ada", "Lovelace").await;
        let token = worker_token(&app, &employee, "employee").await;
        let id = draft(&app, employee_policy(false)).await;

        let (s, body) = app
            .post(&format!("/api/v1/policies/{id}/publish"), json!({}))
            .await;
        assert_eq!(s, 200, "{body}");
        assert_eq!(body["version"], 1);
        assert_eq!(body["status"], "published");

        let (s, mine) = app
            .request(axum::http::Method::GET, "/api/v1/me/policies", &token, None)
            .await;
        assert_eq!(s, 200, "{mine}");
        assert_eq!(mine.as_array().unwrap().len(), 1);
        assert_eq!(mine[0]["version"], 1);
        assert!(mine[0]["acknowledged_at"].is_null());

        let ack_path = format!("/api/v1/policies/{id}/acknowledge");
        let (s, body) = app
            .request(
                axum::http::Method::POST,
                &ack_path,
                &token,
                Some(json!({ "version": 1, "consent": true })),
            )
            .await;
        assert_eq!(s, 201, "{body}");
        assert_eq!(body["policy_version"], 1);

        let (s, _) = app
            .request(
                axum::http::Method::POST,
                &ack_path,
                &token,
                Some(json!({ "version": 1, "consent": true })),
            )
            .await;
        assert_eq!(s, 409);

        // Publishing v2 means the worker has to acknowledge again.
        let (s, _) = app
            .post(&format!("/api/v1/policies/{id}/publish"), json!({}))
            .await;
        assert_eq!(s, 200);
        let (s, status) = app
            .get(&format!("/api/v1/policies/{id}/acknowledgements"))
            .await;
        assert_eq!(s, 200);
        assert_eq!(status[0]["name"], "Ada Lovelace");
        assert!(status[0]["acknowledged_at"].is_null());

        let (s, _) = app
            .request(
                axum::http::Method::POST,
                &ack_path,
                &token,
                Some(json!({ "version": 1, "consent": true })),
            )
            .await;
        assert_eq!(s, 409, "a stale version is a conflict");
    }

    #[tokio::test]
    async fn signature_policies_need_the_legal_name() {
        let app = TestApp::new().await;
        let employee = worker(&app, "employee", "Ada", "Lovelace").await;
        let token = worker_token(&app, &employee, "employee").await;
        let id = draft(&app, employee_policy(true)).await;
        app.post(&format!("/api/v1/policies/{id}/publish"), json!({}))
            .await;
        let ack_path = format!("/api/v1/policies/{id}/acknowledge");

        let (s, body) = app
            .request(
                axum::http::Method::POST,
                &ack_path,
                &token,
                Some(json!({ "version": 1, "typed_name": "Ada Byron", "consent": true })),
            )
            .await;
        assert_eq!(s, 422, "{body}");

        let (s, body) = app
            .request(
                axum::http::Method::POST,
                &ack_path,
                &token,
                Some(json!({ "version": 1, "typed_name": "Ada Lovelace", "consent": true })),
            )
            .await;
        assert_eq!(s, 201, "{body}");
        assert!(body["signature_id"].is_string());
    }

    #[tokio::test]
    async fn contractors_do_not_see_employee_policies_and_agents_cannot_acknowledge() {
        let app = TestApp::new().await;
        let contractor = worker(&app, "contractor", "Grace", "Hopper").await;
        let contractor_token = worker_token(&app, &contractor, "contractor").await;
        let id = draft(&app, employee_policy(false)).await;
        app.post(&format!("/api/v1/policies/{id}/publish"), json!({}))
            .await;

        let (s, mine) = app
            .request(
                axum::http::Method::GET,
                "/api/v1/me/policies",
                &contractor_token,
                None,
            )
            .await;
        assert_eq!(s, 200);
        assert!(mine.as_array().unwrap().is_empty());

        let bot = {
            let (s, u) = app
                .post(
                    "/api/v1/users",
                    json!({ "email": format!("{}@test.dev", hrms_core::ids::new_id()), "display_name": "Bot", "roles": ["employee"] }),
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
            t["token"].as_str().unwrap().to_string()
        };
        let (s, _) = app
            .request(
                axum::http::Method::POST,
                &format!("/api/v1/policies/{id}/acknowledge"),
                &bot,
                Some(json!({ "version": 1, "consent": true })),
            )
            .await;
        assert_eq!(s, 403);
    }

    #[tokio::test]
    async fn completing_an_onboarding_task_is_visible_in_the_database() {
        // Tasks are created by WP-211; here the checklist row is inserted directly.
        let app = TestApp::new().await;
        let employee = worker(&app, "employee", "Ada", "Lovelace").await;
        let token = worker_token(&app, &employee, "employee").await;
        let id = draft(&app, employee_policy(false)).await;
        app.post(&format!("/api/v1/policies/{id}/publish"), json!({}))
            .await;

        let pool = &app.state.store.pool;
        let employee_uuid: uuid::Uuid = employee.parse().unwrap();
        let policy_uuid: uuid::Uuid = id.parse().unwrap();
        let (org,): (uuid::Uuid,) =
            sqlx::query_as("SELECT organization_id FROM workers WHERE id = ?")
                .bind(employee_uuid)
                .fetch_one(pool)
                .await
                .unwrap();
        let checklist = hrms_core::ids::new_id();
        let task = hrms_core::ids::new_id();
        let t = chrono::Utc::now();
        sqlx::query(
            "INSERT INTO onboarding_checklists (id, organization_id, worker_id, status, start_date, state, created_by, created_at)
             VALUES (?, ?, ?, 'open', '2026-01-05', 'FL', ?, ?)",
        )
        .bind(checklist)
        .bind(org)
        .bind(employee_uuid)
        .bind(hrms_core::ids::new_id())
        .bind(t)
        .execute(pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO onboarding_tasks (id, organization_id, checklist_id, worker_id, position, key, title, kind, assignee, policy_id, status, created_at, updated_at)
             VALUES (?, ?, ?, ?, 1, 'policy', 'Read remote work policy', 'acknowledgement', 'worker', ?, 'open', ?, ?)",
        )
        .bind(task)
        .bind(org)
        .bind(checklist)
        .bind(employee_uuid)
        .bind(policy_uuid)
        .bind(t)
        .bind(t)
        .execute(pool)
        .await
        .unwrap();

        let (s, body) = app
            .request(
                axum::http::Method::POST,
                &format!("/api/v1/policies/{id}/acknowledge"),
                &token,
                Some(json!({ "version": 1, "consent": true })),
            )
            .await;
        assert_eq!(s, 201, "{body}");
        let (status,): (String,) =
            sqlx::query_as("SELECT status FROM onboarding_tasks WHERE id = ?")
                .bind(task)
                .fetch_one(pool)
                .await
                .unwrap();
        assert_eq!(status, "done");
    }
}
