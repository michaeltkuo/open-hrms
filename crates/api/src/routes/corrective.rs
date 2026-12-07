//! Corrective actions and PIPs (WP-502). Thin handlers over `hrms_store::corrective`.
use axum::Router;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use hrms_core::corrective::*;
use hrms_store::corrective as store;
use uuid::Uuid;

use crate::AppState;
use crate::client_info::ClientInfo;
use crate::error::ApiResult;
use crate::extract::{Auth, Json, Path};

type Out<T> = ApiResult<axum::Json<T>>;
type Created<T> = ApiResult<(StatusCode, axum::Json<T>)>;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/workers/{id}/corrective-actions",
            get(list_actions).post(create_action),
        )
        .route(
            "/corrective-actions/{id}",
            get(get_action).patch(update_action),
        )
        .route("/corrective-actions/{id}/issue", post(issue_action))
        .route(
            "/corrective-actions/{id}/acknowledge",
            post(acknowledge_action),
        )
        .route("/corrective-actions/{id}/close", post(close_action))
        .route("/me/corrective-actions", get(my_actions))
}

async fn list_actions(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<Vec<CorrectiveAction>> {
    Ok(axum::Json(
        store::list_corrective_actions(&s.store, &a, id).await?,
    ))
}
async fn create_action(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    Json(i): Json<NewCorrectiveAction>,
) -> Created<CorrectiveAction> {
    Ok((
        StatusCode::CREATED,
        axum::Json(store::create_corrective_action(&s.store, &a, id, i).await?),
    ))
}
async fn get_action(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<CorrectiveAction> {
    Ok(axum::Json(
        store::get_corrective_action(&s.store, &a, id).await?,
    ))
}
async fn update_action(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    Json(i): Json<UpdateCorrectiveAction>,
) -> Out<CorrectiveAction> {
    Ok(axum::Json(
        store::update_corrective_action(&s.store, &a, id, i).await?,
    ))
}
async fn issue_action(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<CorrectiveAction> {
    Ok(axum::Json(
        store::issue_corrective_action(&s.store, &a, id).await?,
    ))
}
async fn acknowledge_action(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    client: ClientInfo,
    Json(i): Json<AcknowledgeCorrectiveAction>,
) -> Out<AcknowledgedCorrectiveAction> {
    Ok(axum::Json(
        store::acknowledge_corrective_action(&s.store, &a, id, i, (client.ip, client.user_agent))
            .await?,
    ))
}
async fn close_action(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    Json(i): Json<CloseCorrectiveAction>,
) -> Out<CorrectiveAction> {
    Ok(axum::Json(
        store::close_corrective_action(&s.store, &a, id, i).await?,
    ))
}
async fn my_actions(State(s): State<AppState>, Auth(a): Auth) -> Out<Vec<CorrectiveAction>> {
    Ok(axum::Json(
        store::my_corrective_actions(&s.store, &a).await?,
    ))
}

#[cfg(test)]
mod tests {
    use crate::testing::TestApp;
    use axum::http::Method;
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

    /// A token of the given actor type for a user with the given roles.
    async fn token_of_type(app: &TestApp, roles: &[&str], actor_type: &str) -> String {
        let (s, u) = app
            .post(
                "/api/v1/users",
                json!({ "email": format!("{}@test.dev", hrms_core::ids::new_id()), "display_name": "B", "roles": roles }),
            )
            .await;
        assert_eq!(s, 201, "{u}");
        let (s, t) = app
            .post(
                "/api/v1/tokens",
                json!({ "user_id": u["id"], "name": "t", "actor_type": actor_type }),
            )
            .await;
        assert_eq!(s, 201, "{t}");
        t["token"].as_str().unwrap().to_string()
    }

    fn warning() -> Value {
        json!({
            "level": "written_warning", "incident_date": "2026-03-02",
            "summary": "Late to shift three times",
            "details": "Missed the 9:00 start.",
            "expectations": "Arrive by 9:00.", "consequences": "Further action."
        })
    }

    fn pip(start: &str, end: &str) -> Value {
        json!({
            "level": "pip", "incident_date": "2026-03-02", "summary": "Output quality",
            "expectations": "Ship weekly", "consequences": "Termination if not met",
            "pip_start": start, "pip_end": end
        })
    }

    async fn draft(app: &TestApp, worker_id: &str, body: Value) -> String {
        let (s, a) = app
            .post(
                &format!("/api/v1/workers/{worker_id}/corrective-actions"),
                body,
            )
            .await;
        assert_eq!(s, 201, "{a}");
        assert_eq!(a["status"], "draft");
        a["id"].as_str().unwrap().to_string()
    }

    #[tokio::test]
    async fn create_get_update_and_draft_rules_over_http() {
        let app = TestApp::new().await;
        let w = worker(&app, "employee", "Ana", "Lee").await;
        let id = draft(&app, &w, warning()).await;

        let (s, body) = app.get(&format!("/api/v1/corrective-actions/{id}")).await;
        assert_eq!(s, 200, "{body}");
        assert_eq!(body["level"], "written_warning");

        let (s, body) = app
            .patch(
                &format!("/api/v1/corrective-actions/{id}"),
                json!({ "summary": "Late again" }),
            )
            .await;
        assert_eq!(s, 200, "{body}");
        assert_eq!(body["summary"], "Late again");

        let (s, body) = app
            .get(&format!("/api/v1/workers/{w}/corrective-actions"))
            .await;
        assert_eq!(s, 200);
        assert_eq!(body.as_array().unwrap().len(), 1);

        let (s, body) = app
            .post(&format!("/api/v1/corrective-actions/{id}/issue"), json!({}))
            .await;
        assert_eq!(s, 200, "{body}");
        let (s, _) = app
            .patch(
                &format!("/api/v1/corrective-actions/{id}"),
                json!({ "summary": "Too late" }),
            )
            .await;
        assert_eq!(s, 409);
    }

    #[tokio::test]
    async fn contractor_is_422_and_bad_input_has_standard_shape() {
        let app = TestApp::new().await;
        let c = worker(&app, "contractor", "Grace", "Hopper").await;
        let (s, body) = app
            .post(
                &format!("/api/v1/workers/{c}/corrective-actions"),
                warning(),
            )
            .await;
        assert_eq!(s, 422, "{body}");
        assert_eq!(body["error"]["code"], "validation");

        let w = worker(&app, "employee", "Ana", "Lee").await;
        let (s, body) = app
            .post(
                &format!("/api/v1/workers/{w}/corrective-actions"),
                json!({ "level": "verbal_warning", "incident_date": "2026-03-02", "summary": "x",
                        "expectations": "e", "consequences": "c", "surprise": true }),
            )
            .await;
        assert_eq!(s, 422, "{body}");
    }

    #[tokio::test]
    async fn pip_dates_are_422() {
        let app = TestApp::new().await;
        let w = worker(&app, "employee", "Ana", "Lee").await;
        for (start, end) in [("2026-03-01", "2026-03-01"), ("2026-01-01", "2026-09-01")] {
            let (s, body) = app
                .post(
                    &format!("/api/v1/workers/{w}/corrective-actions"),
                    pip(start, end),
                )
                .await;
            assert_eq!(s, 422, "{body}");
        }
        let (s, _) = app
            .post(
                &format!("/api/v1/workers/{w}/corrective-actions"),
                pip("2026-01-01", "2026-06-30"),
            )
            .await;
        assert_eq!(s, 201);
    }

    #[tokio::test]
    async fn draft_is_invisible_to_the_worker_and_issue_acknowledge_signs() {
        let app = TestApp::new().await;
        let w = worker(&app, "employee", "Ana", "Lee").await;
        let worker_tok = worker_token(&app, &w, "employee").await;
        let id = draft(&app, &w, warning()).await;

        let (s, _) = app
            .get_as(&format!("/api/v1/corrective-actions/{id}"), &worker_tok)
            .await;
        assert_eq!(s, 404);
        let (s, body) = app
            .request(
                Method::GET,
                "/api/v1/me/corrective-actions",
                &worker_tok,
                None,
            )
            .await;
        assert_eq!(s, 200);
        assert!(body.as_array().unwrap().is_empty());

        let (s, _) = app
            .post(&format!("/api/v1/corrective-actions/{id}/issue"), json!({}))
            .await;
        assert_eq!(s, 200);
        let (s, body) = app
            .request(
                Method::GET,
                "/api/v1/me/corrective-actions",
                &worker_tok,
                None,
            )
            .await;
        assert_eq!(s, 200);
        assert_eq!(body.as_array().unwrap().len(), 1);

        let ack = json!({ "typed_name": "Ana Lee", "consent": true, "comment": "Noted." });
        let (s, body) = app
            .request(
                Method::POST,
                &format!("/api/v1/corrective-actions/{id}/acknowledge"),
                &worker_tok,
                Some(ack.clone()),
            )
            .await;
        assert_eq!(s, 200, "{body}");
        assert_eq!(body["status"], "acknowledged");
        assert!(body["signature_id"].is_string());
        assert!(
            body["note"]
                .as_str()
                .unwrap()
                .contains("does not mean you agree")
        );

        let (s, body) = app
            .request(
                Method::POST,
                &format!("/api/v1/corrective-actions/{id}/acknowledge"),
                &worker_tok,
                Some(ack),
            )
            .await;
        assert_eq!(s, 409, "{body}");
    }

    #[tokio::test]
    async fn close_pip_needs_outcome_and_agents_cannot_acknowledge() {
        let app = TestApp::new().await;
        let w = worker(&app, "employee", "Ana", "Lee").await;
        let id = draft(&app, &w, pip("2026-01-01", "2026-03-01")).await;
        app.post(&format!("/api/v1/corrective-actions/{id}/issue"), json!({}))
            .await;
        let (s, body) = app
            .post(&format!("/api/v1/corrective-actions/{id}/close"), json!({}))
            .await;
        assert_eq!(s, 422, "{body}");
        let (s, body) = app
            .post(
                &format!("/api/v1/corrective-actions/{id}/close"),
                json!({ "outcome": "successful" }),
            )
            .await;
        assert_eq!(s, 200, "{body}");
        assert_eq!(body["status"], "closed");
        assert_eq!(body["outcome"], "successful");

        let w2 = worker(&app, "employee", "Ben", "Kim").await;
        let id2 = draft(&app, &w2, warning()).await;
        app.post(
            &format!("/api/v1/corrective-actions/{id2}/issue"),
            json!({}),
        )
        .await;
        let bot = token_of_type(&app, &["employee"], "agent").await;
        let (s, _) = app
            .request(
                Method::POST,
                &format!("/api/v1/corrective-actions/{id2}/acknowledge"),
                &bot,
                Some(json!({ "typed_name": "Ben Kim", "consent": true })),
            )
            .await;
        assert_eq!(s, 403);
    }

    #[tokio::test]
    async fn unauthenticated_requests_are_401() {
        let app = TestApp::new().await;
        let (s, _) = app
            .get_as("/api/v1/me/corrective-actions", "hrms_bad")
            .await;
        assert_eq!(s, 401);
    }
}
