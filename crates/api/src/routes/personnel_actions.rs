//! Personnel action routes (WP-104). Thin handlers over `hrms_store::personnel_actions`.
//! `GET /workers/{id}/history` lives here too: it is the same list, filtered to one worker.
use axum::Router;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use chrono::Utc;
use hrms_core::auth::{ActorType, Permission};
use hrms_core::personnel_actions::{
    ActionStatus, DecisionInput, NewPersonnelAction, PersonnelAction, validate_decision,
};
use hrms_core::{Error, FieldError};
use hrms_store::pending as pending_store;
use hrms_store::personnel_actions as store;
use hrms_store::workers;
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use crate::AppState;
use crate::error::{ApiError, ApiResult};
use crate::extract::{Auth, Json, PageQuery, Path, Query, paged_json};
use crate::pending_registry::PERSONNEL_ACTION_APPROVE;

type Out<T> = ApiResult<axum::Json<T>>;
type Created<T> = ApiResult<(StatusCode, axum::Json<T>)>;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/personnel-actions", get(list_actions).post(request_action))
        .route("/personnel-actions/{id}", get(get_action))
        .route("/personnel-actions/{id}/approve", post(approve_action))
        .route("/personnel-actions/{id}/reject", post(reject_action))
        .route("/personnel-actions/{id}/cancel", post(cancel_action))
        .route("/workers/{id}/history", get(worker_history))
}

/// Query string for `GET /personnel-actions`.
#[derive(Deserialize)]
struct ListQuery {
    worker_id: Option<Uuid>,
    status: Option<ActionStatus>,
}

/// Actions, newest effective date first. `limit` (1..=1000, default 1000) and `offset` page the
/// list; `X-Total-Count` carries the total before paging.
async fn list_actions(
    State(s): State<AppState>,
    Auth(a): Auth,
    Query(f): Query<ListQuery>,
    Query(p): Query<PageQuery>,
) -> ApiResult<Response> {
    let (rows, total) =
        store::list_actions(&s.store, &a, f.worker_id, f.status, p.page(1000)?).await?;
    Ok(paged_json(rows, total))
}

async fn request_action(
    State(s): State<AppState>,
    Auth(a): Auth,
    Json(i): Json<NewPersonnelAction>,
) -> Created<PersonnelAction> {
    Ok((
        StatusCode::CREATED,
        axum::Json(store::request_action(&s.store, &a, i).await?),
    ))
}

async fn get_action(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<PersonnelAction> {
    Ok(axum::Json(store::get_action(&s.store, &a, id).await?))
}

/// Approve takes an optional decision note. An empty body means no note (WP-112).
/// An agent token does not approve: the approval is queued as a pending action for a person (WP-208)
/// and the response is 202 with that pending action.
async fn approve_action(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    body: Bytes,
) -> ApiResult<Response> {
    let input = decision_input(&body)?;
    if a.actor_type == ActorType::Agent {
        validate_decision(&input, false)?;
        let action = store::get_action(&s.store, &a, id).await?;
        let worker = workers::get_worker(&s.store, &a, action.worker_id).await?;
        let summary = format!(
            "Approve {} for {} effective {}",
            action.action_type.as_str(),
            worker.display_name(),
            action.effective_date
        );
        let payload = json!({ "id": id, "decision_note": input.decision_note });
        let pending = pending_store::create_pending(
            &s.store,
            &a,
            PERSONNEL_ACTION_APPROVE,
            &summary,
            payload,
            Permission::PersonnelActionsApprove,
        )
        .await?;
        return Ok((StatusCode::ACCEPTED, axum::Json(pending)).into_response());
    }
    let today = Utc::now().date_naive();
    Ok(axum::Json(store::approve_action(&s.store, &a, id, input, today).await?).into_response())
}

/// Parses an optional decision body: empty or whitespace means `DecisionInput::default()`.
fn decision_input(body: &[u8]) -> ApiResult<DecisionInput> {
    if body.iter().all(u8::is_ascii_whitespace) {
        return Ok(DecisionInput::default());
    }
    serde_json::from_slice(body).map_err(|e| {
        ApiError(Error::Validation(vec![FieldError::new(
            "_body",
            e.to_string(),
        )]))
    })
}

async fn reject_action(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    Json(i): Json<DecisionInput>,
) -> Out<PersonnelAction> {
    Ok(axum::Json(store::reject_action(&s.store, &a, id, i).await?))
}

async fn cancel_action(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<PersonnelAction> {
    Ok(axum::Json(store::cancel_action(&s.store, &a, id).await?))
}

/// A worker's history. The worker may read their own (WP-112); others need `PersonnelActionsRead`.
async fn worker_history(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<Vec<PersonnelAction>> {
    Ok(axum::Json(store::worker_history(&s.store, &a, id).await?))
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
    use serde_json::{Value, json};

    /// Creates an employer and a candidate worker. Returns the worker id.
    async fn candidate(app: &TestApp) -> String {
        let (s, e) = app
            .post(
                "/api/v1/legal-employers",
                json!({
                    // Employer names are unique, so each candidate gets its own employer.
                    "name": format!("Studio {}", hrms_core::ids::new_id()),
                    "address": { "line1": "1 Main St", "city": "Orlando", "state": "FL", "postal_code": "32801" }
                }),
            )
            .await;
        assert_eq!(s, 201, "{e}");
        let (s, w) = app
            .post(
                "/api/v1/workers",
                json!({
                    "legal_first_name": "Ada", "legal_last_name": "Lovelace",
                    "worker_type": "employee", "legal_employer_id": e["id"],
                    "flsa_status": "non_exempt"
                }),
            )
            .await;
        assert_eq!(s, 201, "{w}");
        w["id"].as_str().unwrap().to_string()
    }

    fn hire(worker_id: &str, effective: &str) -> Value {
        json!({
            "worker_id": worker_id, "action_type": "hire", "effective_date": effective,
            "reason_code": "new_hire",
            "change": { "status": "active", "start_date": effective }
        })
    }

    /// A change that an active worker can take (a hire is refused once the worker is active).
    fn role_change(worker_id: &str, effective: &str) -> Value {
        json!({
            "worker_id": worker_id, "action_type": "role_change", "effective_date": effective,
            "reason_code": "promotion",
            "change": { "flsa_status": "exempt" }
        })
    }

    #[tokio::test]
    async fn request_approve_apply_over_http() {
        let app = TestApp::new().await;
        let w = candidate(&app).await;

        let (s, past) = app
            .post("/api/v1/personnel-actions", hire(&w, "2020-01-05"))
            .await;
        assert_eq!(s, 201, "{past}");
        assert_eq!(past["status"], "pending");
        let past_id = past["id"].as_str().unwrap().to_string();

        let (s, body) = app
            .post(
                &format!("/api/v1/personnel-actions/{past_id}/approve"),
                json!({}),
            )
            .await;
        assert_eq!(s, 200, "{body}");
        assert_eq!(body["status"], "applied");

        let (s, worker) = app.get(&format!("/api/v1/workers/{w}")).await;
        assert_eq!(s, 200);
        assert_eq!(worker["status"], "active");
        assert_eq!(worker["start_date"], "2020-01-05");

        let (s, future) = app
            .post("/api/v1/personnel-actions", role_change(&w, "2099-01-01"))
            .await;
        assert_eq!(s, 201, "{future}");
        let future_id = future["id"].as_str().unwrap().to_string();
        let (s, body) = app
            .post(
                &format!("/api/v1/personnel-actions/{future_id}/approve"),
                json!({}),
            )
            .await;
        assert_eq!(s, 200, "{body}");
        assert_eq!(body["status"], "approved");

        let (s, list) = app.get("/api/v1/personnel-actions?status=approved").await;
        assert_eq!(s, 200);
        assert_eq!(list.as_array().unwrap().len(), 1);

        let (s, history) = app.get(&format!("/api/v1/workers/{w}/history")).await;
        assert_eq!(s, 200);
        let history = history.as_array().unwrap();
        assert_eq!(history.len(), 2);
        assert_eq!(history[0]["effective_date"], "2099-01-01");
        assert_eq!(history[1]["effective_date"], "2020-01-05");
    }

    #[tokio::test]
    async fn approve_with_no_body_is_allowed() {
        let app = TestApp::new().await;
        let w = candidate(&app).await;
        let (_, a) = app
            .post("/api/v1/personnel-actions", hire(&w, "2020-01-05"))
            .await;
        let id = a["id"].as_str().unwrap().to_string();
        let (s, body) = app
            .request(
                axum::http::Method::POST,
                &format!("/api/v1/personnel-actions/{id}/approve"),
                &app.token,
                None,
            )
            .await;
        assert_eq!(s, 200, "{body}");
        assert_eq!(body["status"], "applied");
        assert!(body["decision_note"].is_null());

        // A body that is not JSON is still a validation error.
        let other = candidate(&app).await;
        let (_, b) = app
            .post("/api/v1/personnel-actions", hire(&other, "2099-01-05"))
            .await;
        let id = b["id"].as_str().unwrap().to_string();
        let (s, body) = app
            .post(
                &format!("/api/v1/personnel-actions/{id}/approve"),
                json!({ "decision_note": 5 }),
            )
            .await;
        assert_eq!(s, 422, "{body}");
        assert_eq!(body["error"]["code"], "validation");
    }

    #[tokio::test]
    async fn employee_reads_own_history_only() {
        let app = TestApp::new().await;
        let w = candidate(&app).await;
        let (_, a) = app
            .post("/api/v1/personnel-actions", hire(&w, "2020-01-05"))
            .await;
        let id = a["id"].as_str().unwrap().to_string();
        app.post(
            &format!("/api/v1/personnel-actions/{id}/approve"),
            json!({}),
        )
        .await;

        // An employee linked to the worker, and a second worker they are not linked to.
        let (s, e) = app
            .post(
                "/api/v1/legal-employers",
                json!({
                    "name": "Other LLC",
                    "address": { "line1": "2 Main St", "city": "Orlando", "state": "FL", "postal_code": "32801" }
                }),
            )
            .await;
        assert_eq!(s, 201, "{e}");
        let (_, other) = app
            .post(
                "/api/v1/workers",
                json!({
                    "legal_first_name": "Grace", "legal_last_name": "Hopper",
                    "worker_type": "employee", "legal_employer_id": e["id"],
                    "flsa_status": "non_exempt"
                }),
            )
            .await;
        let other_id = other["id"].as_str().unwrap().to_string();

        let (s, user) = app
            .post(
                "/api/v1/users",
                json!({ "email": "ada-login@test.dev", "display_name": "Ada",
                        "roles": ["employee"], "worker_id": w }),
            )
            .await;
        assert_eq!(s, 201, "{user}");
        let (s, tok) = app
            .post(
                "/api/v1/tokens",
                json!({ "user_id": user["id"], "name": "t", "actor_type": "user" }),
            )
            .await;
        assert_eq!(s, 201, "{tok}");
        let employee = tok["token"].as_str().unwrap().to_string();

        let (s, history) = app
            .get_as(&format!("/api/v1/workers/{w}/history"), &employee)
            .await;
        assert_eq!(s, 200, "{history}");
        assert_eq!(history.as_array().unwrap().len(), 1);

        let (s, body) = app
            .get_as(&format!("/api/v1/workers/{other_id}/history"), &employee)
            .await;
        assert_eq!(s, 403, "{body}");
        let (s, _) = app.get_as("/api/v1/personnel-actions", &employee).await;
        assert_eq!(s, 403);
    }

    #[tokio::test]
    async fn reject_needs_note_and_cancel_flow() {
        let app = TestApp::new().await;
        let w = candidate(&app).await;
        let (_, a) = app
            .post("/api/v1/personnel-actions", hire(&w, "2020-01-05"))
            .await;
        let id = a["id"].as_str().unwrap().to_string();

        let (s, body) = app
            .post(&format!("/api/v1/personnel-actions/{id}/reject"), json!({}))
            .await;
        assert_eq!(s, 422, "{body}");
        assert_eq!(body["error"]["code"], "validation");

        let (s, body) = app
            .post(
                &format!("/api/v1/personnel-actions/{id}/reject"),
                json!({ "decision_note": "duplicate" }),
            )
            .await;
        assert_eq!(s, 200, "{body}");
        assert_eq!(body["status"], "rejected");

        let (s, body) = app
            .post(&format!("/api/v1/personnel-actions/{id}/cancel"), json!({}))
            .await;
        assert_eq!(s, 409, "{body}");
    }

    #[tokio::test]
    async fn manager_request_only_and_bad_input_is_422() {
        let app = TestApp::new().await;
        let w = candidate(&app).await;
        let manager = scoped_manager(&app, &w).await;

        let (s, body) = app
            .post_as(
                "/api/v1/personnel-actions",
                &manager,
                hire(&w, "2020-01-05"),
            )
            .await;
        assert_eq!(s, 201, "{body}");
        let id = body["id"].as_str().unwrap().to_string();

        let (s, body) = app
            .post_as(
                &format!("/api/v1/personnel-actions/{id}/approve"),
                &manager,
                json!({}),
            )
            .await;
        assert_eq!(s, 403, "{body}");

        let (s, body) = app
            .post(
                "/api/v1/personnel-actions",
                json!({ "worker_id": w, "action_type": "not_a_type", "effective_date": "2020-01-05", "reason_code": "x" }),
            )
            .await;
        assert_eq!(s, 422, "{body}");

        let (s, body) = app.get("/api/v1/personnel-actions?status=bogus").await;
        assert_eq!(s, 422, "{body}");
    }

    /// An agent's approval is queued (202) for a person, who then approves it (WP-208).
    #[tokio::test]
    async fn agent_approval_is_queued_for_a_person() {
        let app = TestApp::new().await;
        let w = candidate(&app).await;
        let (_, h) = app
            .post("/api/v1/personnel-actions", hire(&w, "2020-01-05"))
            .await;
        let (s, body) = app
            .post(
                &format!(
                    "/api/v1/personnel-actions/{}/approve",
                    h["id"].as_str().unwrap()
                ),
                json!({}),
            )
            .await;
        assert_eq!(s, 200, "{body}");
        let (_, r) = app
            .post("/api/v1/personnel-actions", role_change(&w, "2099-01-01"))
            .await;
        let personnel_id = r["id"].as_str().unwrap().to_string();

        // An HR admin to be told, and an agent token that acts with HR admin rights.
        let hr = app.token_for(&["hr_admin"]).await;
        let email = format!("{}@test.dev", hrms_core::ids::new_id());
        let (s, u) = app
            .post(
                "/api/v1/users",
                json!({ "email": email, "display_name": "Bot", "roles": ["hr_admin"] }),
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
        let bot = t["token"].as_str().unwrap().to_string();

        let (s, pending) = app
            .post_as(
                &format!("/api/v1/personnel-actions/{personnel_id}/approve"),
                &bot,
                json!({}),
            )
            .await;
        assert_eq!(s, 202, "{pending}");
        assert_eq!(pending["status"], "pending");
        assert_eq!(pending["kind"], "personnel_action.approve");
        let pending_id = pending["id"].as_str().unwrap().to_string();

        let (_, action) = app
            .get(&format!("/api/v1/personnel-actions/{personnel_id}"))
            .await;
        assert_eq!(action["status"], "pending");

        let (s, notes) = app.get_as("/api/v1/notifications", &hr).await;
        assert_eq!(s, 200, "{notes}");
        assert!(
            notes
                .as_array()
                .unwrap()
                .iter()
                .any(|n| n["kind"] == "pending_action"),
            "{notes}"
        );

        let (s, body) = app
            .post(
                &format!("/api/v1/pending-actions/{pending_id}/approve"),
                json!({}),
            )
            .await;
        assert_eq!(s, 200, "{body}");
        let (_, action) = app
            .get(&format!("/api/v1/personnel-actions/{personnel_id}"))
            .await;
        assert_eq!(action["status"], "approved");
    }
}
