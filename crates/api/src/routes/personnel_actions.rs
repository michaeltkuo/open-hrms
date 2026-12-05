//! Personnel action routes (WP-104). Thin handlers over `hrms_store::personnel_actions`.
//! `GET /workers/{id}/history` lives here too: it is the same list, filtered to one worker.
use axum::Router;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use chrono::Utc;
use hrms_core::personnel_actions::{
    ActionStatus, DecisionInput, NewPersonnelAction, PersonnelAction,
};
use hrms_core::{Error, FieldError};
use hrms_store::personnel_actions as store;
use serde::Deserialize;
use uuid::Uuid;

use crate::AppState;
use crate::error::{ApiError, ApiResult};
use crate::extract::{Auth, Json};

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

fn bad_query(e: QueryRejection) -> ApiError {
    ApiError(Error::Validation(vec![FieldError::new(
        "_query",
        e.body_text(),
    )]))
}

async fn list_actions(
    State(s): State<AppState>,
    Auth(a): Auth,
    q: Result<Query<ListQuery>, QueryRejection>,
) -> Out<Vec<PersonnelAction>> {
    let Query(f) = q.map_err(bad_query)?;
    Ok(axum::Json(
        store::list_actions(&s.store, &a, f.worker_id, f.status).await?,
    ))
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

async fn approve_action(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    Json(i): Json<DecisionInput>,
) -> Out<PersonnelAction> {
    let today = Utc::now().date_naive();
    Ok(axum::Json(
        store::approve_action(&s.store, &a, id, i, today).await?,
    ))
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

async fn worker_history(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<Vec<PersonnelAction>> {
    Ok(axum::Json(
        store::list_actions(&s.store, &a, Some(id), None).await?,
    ))
}

#[cfg(test)]
mod tests {
    use crate::testing::TestApp;
    use serde_json::{Value, json};

    /// Creates an employer and a candidate worker. Returns the worker id.
    async fn candidate(app: &TestApp) -> String {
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
            .post("/api/v1/personnel-actions", hire(&w, "2099-01-01"))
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
        let manager = app.token_for(&["manager"]).await;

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
}
