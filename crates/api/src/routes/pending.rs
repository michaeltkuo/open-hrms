//! Pending agent actions (WP-208). Thin handlers over `hrms_store::pending`. Only people decide;
//! approving runs the executor registered for the action's kind (`crate::pending_registry`).
use axum::Router;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Path, Query, State};
use axum::routing::{get, post};
use hrms_core::pending::{PendingAction, PendingStatus};
use hrms_core::{Error, FieldError};
use hrms_store::pending::{self as store, Decision};
use serde::Deserialize;
use uuid::Uuid;

use crate::AppState;
use crate::error::{ApiError, ApiResult};
use crate::extract::{Auth, Json};
use crate::pending_registry::{executor, required_permission};

type Out<T> = ApiResult<axum::Json<T>>;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/pending-actions", get(list_pending))
        .route("/pending-actions/{id}", get(get_pending))
        .route("/pending-actions/{id}/approve", post(approve))
        .route("/pending-actions/{id}/reject", post(reject))
}

/// Query string for `GET /pending-actions`.
#[derive(Deserialize)]
struct ListQuery {
    status: Option<PendingStatus>,
}

fn bad_query(e: QueryRejection) -> ApiError {
    ApiError(Error::Validation(vec![FieldError::new(
        "_query",
        e.body_text(),
    )]))
}

async fn list_pending(
    State(s): State<AppState>,
    Auth(a): Auth,
    q: Result<Query<ListQuery>, QueryRejection>,
) -> Out<Vec<PendingAction>> {
    let Query(f) = q.map_err(bad_query)?;
    Ok(axum::Json(
        store::list_pending(&s.store, &a, f.status).await?,
    ))
}

async fn get_pending(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<PendingAction> {
    Ok(axum::Json(store::get_pending(&s.store, &a, id).await?))
}

/// Runs the executor as the approving person, then records the outcome. An executor error marks the
/// action `failed` and returns that error's status. An unknown kind is marked `failed` and gives 422.
async fn approve(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<PendingAction> {
    if !a.is_human() {
        return Err(Error::Forbidden("only a person can approve a pending action".into()).into());
    }
    let pending = store::get_pending(&s.store, &a, id).await?;
    if pending.status != PendingStatus::Pending {
        return Err(Error::Conflict(format!(
            "pending action is {}, not pending",
            pending.status.as_str()
        ))
        .into());
    }
    if let Some(p) = required_permission(&pending.kind) {
        a.require(p)?;
    }
    let Some(run) = executor(&pending.kind) else {
        let error = format!("no executor for kind {}", pending.kind);
        store::decide(&s.store, &a, id, Decision::Failed { error }).await?;
        return Err(Error::Validation(vec![FieldError::new(
            "kind",
            "no executor is registered for this kind",
        )])
        .into());
    };
    match run(s.clone(), a.clone(), pending.payload.clone()).await {
        Ok(result) => Ok(axum::Json(
            store::decide(&s.store, &a, id, Decision::Approved { result }).await?,
        )),
        // A permission refusal is about this person, not the action: leave it pending for someone else.
        Err(ApiError(e @ Error::Forbidden(_))) => Err(ApiError(e)),
        Err(ApiError(e)) => {
            store::decide(
                &s.store,
                &a,
                id,
                Decision::Failed {
                    error: e.to_string(),
                },
            )
            .await?;
            Err(ApiError(e))
        }
    }
}

/// Body of `POST /pending-actions/{id}/reject`. The note is required; the store checks it.
#[derive(Deserialize)]
struct RejectBody {
    note: Option<String>,
}

async fn reject(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    Json(b): Json<RejectBody>,
) -> Out<PendingAction> {
    let note = b.note.unwrap_or_default();
    let pending = store::get_pending(&s.store, &a, id).await?;
    if let Some(p) = required_permission(&pending.kind) {
        a.require(p)?;
    }
    Ok(axum::Json(
        store::decide(&s.store, &a, id, Decision::Rejected { note }).await?,
    ))
}

#[cfg(test)]
mod tests {
    use crate::testing::TestApp;
    use serde_json::{Value, json};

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

    /// An active worker: a hire approved for a past date, so a later role change can be requested.
    async fn active_worker(app: &TestApp) -> String {
        let w = candidate(app).await;
        let (_, h) = app
            .post(
                "/api/v1/personnel-actions",
                json!({
                    "worker_id": w, "action_type": "hire", "effective_date": "2020-01-05",
                    "reason_code": "new_hire",
                    "change": { "status": "active", "start_date": "2020-01-05" }
                }),
            )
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
        w
    }

    /// A future role change requested by the owner. Returns the personnel action id.
    async fn role_change(app: &TestApp, worker: &str) -> String {
        let (s, a) = app
            .post(
                "/api/v1/personnel-actions",
                json!({
                    "worker_id": worker, "action_type": "role_change", "effective_date": "2099-01-01",
                    "reason_code": "promotion", "change": { "flsa_status": "exempt" }
                }),
            )
            .await;
        assert_eq!(s, 201, "{a}");
        a["id"].as_str().unwrap().to_string()
    }

    /// An agent token for a user with `roles`.
    async fn agent_token(app: &TestApp, roles: &[&str]) -> String {
        let email = format!("{}@test.dev", hrms_core::ids::new_id());
        let (s, u) = app
            .post(
                "/api/v1/users",
                json!({ "email": email, "display_name": "Bot", "roles": roles }),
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
    }

    /// Queues an approval as an agent and returns the pending action id.
    async fn queue_approval(app: &TestApp, bot: &str, personnel_id: &str) -> String {
        let (s, p) = app
            .post_as(
                &format!("/api/v1/personnel-actions/{personnel_id}/approve"),
                bot,
                json!({}),
            )
            .await;
        assert_eq!(s, 202, "{p}");
        p["id"].as_str().unwrap().to_string()
    }

    #[tokio::test]
    async fn approve_runs_the_executor_and_records_the_result() {
        let app = TestApp::new().await;
        let w = active_worker(&app).await;
        let personnel = role_change(&app, &w).await;
        let bot = agent_token(&app, &["hr_admin"]).await;
        let pid = queue_approval(&app, &bot, &personnel).await;

        let (s, body) = app
            .post(&format!("/api/v1/pending-actions/{pid}/approve"), json!({}))
            .await;
        assert_eq!(s, 200, "{body}");
        assert_eq!(body["status"], "approved");
        assert_eq!(body["result"]["status"], "approved");

        let (_, action) = app
            .get(&format!("/api/v1/personnel-actions/{personnel}"))
            .await;
        assert_eq!(action["status"], "approved");

        let (s, body) = app
            .post(&format!("/api/v1/pending-actions/{pid}/approve"), json!({}))
            .await;
        assert_eq!(s, 409, "{body}");
    }

    #[tokio::test]
    async fn agent_cannot_approve_or_reject() {
        let app = TestApp::new().await;
        let w = active_worker(&app).await;
        let personnel = role_change(&app, &w).await;
        let bot = agent_token(&app, &["hr_admin"]).await;
        let pid = queue_approval(&app, &bot, &personnel).await;

        let (s, body) = app
            .post_as(
                &format!("/api/v1/pending-actions/{pid}/approve"),
                &bot,
                json!({}),
            )
            .await;
        assert_eq!(s, 403, "{body}");
        let (s, body) = app
            .post_as(
                &format!("/api/v1/pending-actions/{pid}/reject"),
                &bot,
                json!({ "note": "no" }),
            )
            .await;
        assert_eq!(s, 403, "{body}");
        let (s, _) = app.get_as("/api/v1/pending-actions", &bot).await;
        assert_eq!(s, 403);
    }

    #[tokio::test]
    async fn reject_needs_a_note() {
        let app = TestApp::new().await;
        let w = active_worker(&app).await;
        let personnel = role_change(&app, &w).await;
        let bot = agent_token(&app, &["hr_admin"]).await;
        let pid = queue_approval(&app, &bot, &personnel).await;

        let (s, body) = app
            .post(&format!("/api/v1/pending-actions/{pid}/reject"), json!({}))
            .await;
        assert_eq!(s, 422, "{body}");
        assert_eq!(body["error"]["code"], "validation");

        let (s, body) = app
            .post(
                &format!("/api/v1/pending-actions/{pid}/reject"),
                json!({ "note": "wait for the review" }),
            )
            .await;
        assert_eq!(s, 200, "{body}");
        assert_eq!(body["status"], "rejected");
        assert_eq!(body["decision_note"], "wait for the review");

        // The personnel action is untouched by a rejected queue entry.
        let (_, action) = app
            .get(&format!("/api/v1/personnel-actions/{personnel}"))
            .await;
        assert_eq!(action["status"], "pending");
    }

    #[tokio::test]
    async fn executor_failure_marks_the_action_failed() {
        let app = TestApp::new().await;
        let w = active_worker(&app).await;
        let personnel = role_change(&app, &w).await;
        let bot = agent_token(&app, &["hr_admin"]).await;
        let pid = queue_approval(&app, &bot, &personnel).await;

        let (s, _) = app
            .post(
                &format!("/api/v1/personnel-actions/{personnel}/cancel"),
                json!({}),
            )
            .await;
        assert_eq!(s, 200);

        let (s, body) = app
            .post(&format!("/api/v1/pending-actions/{pid}/approve"), json!({}))
            .await;
        assert_eq!(s, 409, "{body}");
        let (s, body) = app.get(&format!("/api/v1/pending-actions/{pid}")).await;
        assert_eq!(s, 200);
        assert_eq!(body["status"], "failed");
        assert!(
            body["result"]["error"]
                .as_str()
                .unwrap()
                .contains("cancelled")
        );
    }

    #[tokio::test]
    async fn unknown_kind_fails_with_422() {
        let app = TestApp::new().await;
        let store = app.state.store.clone();
        let owner = hrms_store::users::authenticate(&store, &app.token)
            .await
            .unwrap();
        let p = hrms_store::pending::create_pending(
            &store,
            &owner,
            "no.such.kind",
            "Do something unknown",
            Value::Null,
            hrms_core::auth::Permission::PersonnelActionsApprove,
        )
        .await
        .unwrap();

        let (s, body) = app
            .post(
                &format!("/api/v1/pending-actions/{}/approve", p.id),
                json!({}),
            )
            .await;
        assert_eq!(s, 422, "{body}");
        let (_, after) = app.get(&format!("/api/v1/pending-actions/{}", p.id)).await;
        assert_eq!(after["status"], "failed");
    }

    #[tokio::test]
    async fn list_filters_by_status() {
        let app = TestApp::new().await;
        let w = active_worker(&app).await;
        let personnel = role_change(&app, &w).await;
        let bot = agent_token(&app, &["hr_admin"]).await;
        queue_approval(&app, &bot, &personnel).await;

        let (s, all) = app.get("/api/v1/pending-actions").await;
        assert_eq!(s, 200);
        assert_eq!(all.as_array().unwrap().len(), 1);
        let (s, pending) = app.get("/api/v1/pending-actions?status=pending").await;
        assert_eq!(s, 200);
        assert_eq!(pending.as_array().unwrap().len(), 1);
        let (s, approved) = app.get("/api/v1/pending-actions?status=approved").await;
        assert_eq!(s, 200);
        assert!(approved.as_array().unwrap().is_empty());
        let (s, body) = app.get("/api/v1/pending-actions?status=bogus").await;
        assert_eq!(s, 422, "{body}");
    }
}
