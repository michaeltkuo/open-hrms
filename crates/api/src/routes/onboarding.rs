//! WP-211: onboarding checklists, tasks, forms and the new-hire report (PRD §6.5). Thin handlers over
//! `hrms_store::onboarding`.
use axum::Router;
use axum::extract::State;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use chrono::NaiveDate;
use hrms_core::Error;
use hrms_core::forms::{FormDef, all_forms};
use hrms_core::onboarding::*;
use hrms_store::onboarding as store;
use serde::Deserialize;
use serde_json::{Map, Value};
use uuid::Uuid;

use crate::AppState;
use crate::error::{ApiError, ApiResult};
use crate::extract::{Auth, Json, Path, Query};

type Out<T> = ApiResult<axum::Json<T>>;
type Created<T> = ApiResult<(StatusCode, axum::Json<T>)>;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/workers/{id}/onboarding",
            get(get_worker_checklist).post(start_checklist),
        )
        .route("/onboarding", get(list_open))
        .route("/onboarding/new-hire-report", get(new_hire_report))
        .route("/onboarding/{checklist_id}/tasks", post(add_task))
        .route("/onboarding-tasks/{id}/complete", post(complete_task))
        .route("/onboarding-tasks/{id}/waive", post(waive_task))
        .route("/onboarding-tasks/{id}/answers", get(task_answers))
        .route("/forms", get(forms))
        .route("/me/onboarding", get(my_checklist))
}

/// The worker's checklist, or 404 when there is none yet.
fn found(c: Option<Checklist>) -> Out<Checklist> {
    c.map(axum::Json)
        .ok_or(ApiError(Error::NotFound("onboarding_checklist")))
}

async fn start_checklist(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(worker_id): Path<Uuid>,
    Json(i): Json<NewChecklist>,
) -> Created<Checklist> {
    Ok((
        StatusCode::CREATED,
        axum::Json(store::generate_checklist(&s.store, &a, worker_id, i.start_date).await?),
    ))
}

async fn get_worker_checklist(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(worker_id): Path<Uuid>,
) -> Out<Checklist> {
    found(store::get_checklist(&s.store, &a, worker_id).await?)
}

async fn my_checklist(State(s): State<AppState>, Auth(a): Auth) -> Out<Checklist> {
    let worker_id = a
        .worker_id
        .ok_or(ApiError(Error::NotFound("onboarding_checklist")))?;
    found(store::get_checklist(&s.store, &a, worker_id).await?)
}

async fn list_open(State(s): State<AppState>, Auth(a): Auth) -> Out<Vec<ChecklistSummary>> {
    Ok(axum::Json(store::list_open(&s.store, &a).await?))
}

async fn add_task(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(checklist_id): Path<Uuid>,
    Json(i): Json<NewTask>,
) -> Created<Task> {
    let task = store::add_task(
        &s.store,
        &a,
        checklist_id,
        i.title,
        i.assignee,
        i.due_date,
        i.required.unwrap_or(true),
    )
    .await?;
    Ok((StatusCode::CREATED, axum::Json(task)))
}

async fn complete_task(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    Json(i): Json<CompleteTask>,
) -> Out<Task> {
    Ok(axum::Json(store::complete_task(&s.store, &a, id, i).await?))
}

async fn waive_task(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    Json(i): Json<WaiveTask>,
) -> Out<Task> {
    Ok(axum::Json(
        store::waive_task(&s.store, &a, id, i.note).await?,
    ))
}

async fn task_answers(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<Map<String, Value>> {
    Ok(axum::Json(store::get_task_answers(&s.store, &a, id).await?))
}

/// Every form definition. Any signed-in user may read them.
async fn forms(Auth(_a): Auth) -> Out<Vec<FormDef>> {
    Ok(axum::Json(all_forms().to_vec()))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReportQuery {
    state: String,
    from: NaiveDate,
    to: NaiveDate,
}

/// The new-hire report as CSV for one state and start-date range.
async fn new_hire_report(
    State(s): State<AppState>,
    Auth(a): Auth,
    Query(q): Query<ReportQuery>,
) -> ApiResult<Response> {
    let csv = store::new_hire_report_csv(&s.store, &a, &q.state, q.from, q.to).await?;
    Ok(([(header::CONTENT_TYPE, "text/csv; charset=utf-8")], csv).into_response())
}

#[cfg(test)]
mod tests {
    use crate::testing::TestApp;
    use serde_json::json;

    /// A Florida employer with a location and one employee at that location. Returns the worker id.
    async fn fl_employee(app: &TestApp, email: &str) -> String {
        let (s, e) = app
            .post(
                "/api/v1/legal-employers",
                json!({
                    "name": format!("Studio {email}"), "ein": "12-3456789",
                    "address": { "line1": "1 Main St", "city": "Orlando", "state": "FL", "postal_code": "32801" }
                }),
            )
            .await;
        assert_eq!(s, 201, "{e}");
        let (s, l) = app
            .post(
                "/api/v1/work-locations",
                json!({
                    "legal_employer_id": e["id"], "name": "HQ",
                    "address": { "line1": "1 Main St", "city": "Orlando", "state": "FL", "postal_code": "32801" },
                    "time_zone": "America/New_York"
                }),
            )
            .await;
        assert_eq!(s, 201, "{l}");
        let (s, w) = app
            .post(
                "/api/v1/workers",
                json!({
                    "legal_first_name": "Ana", "legal_last_name": "Diaz", "email": email,
                    "worker_type": "employee", "flsa_status": "non_exempt",
                    "legal_employer_id": e["id"], "home_location_id": l["id"]
                }),
            )
            .await;
        assert_eq!(s, 201, "{w}");
        w["id"].as_str().unwrap().to_string()
    }

    #[tokio::test]
    async fn checklist_lifecycle_over_http() {
        let app = TestApp::new().await;
        let worker = fl_employee(&app, "ana@test.dev").await;

        let (s, body) = app
            .post(
                &format!("/api/v1/workers/{worker}/onboarding"),
                json!({ "start_date": "2026-05-04" }),
            )
            .await;
        assert_eq!(s, 201, "{body}");
        let tasks = body["tasks"].as_array().unwrap();
        assert!(tasks.iter().any(|t| t["key"] == "w4"));
        assert_eq!(body["status"], "open");

        let (s, body) = app
            .post(
                &format!("/api/v1/workers/{worker}/onboarding"),
                json!({ "start_date": "2026-05-04" }),
            )
            .await;
        assert_eq!(s, 409, "{body}");

        let (s, body) = app
            .get(&format!("/api/v1/workers/{worker}/onboarding"))
            .await;
        assert_eq!(s, 200);
        assert_eq!(body["worker_id"], worker);

        let (s, body) = app.get("/api/v1/onboarding").await;
        assert_eq!(s, 200);
        assert_eq!(body.as_array().unwrap().len(), 1);
        assert_eq!(body[0]["total"], tasks.len());

        let (s, body) = app.get("/api/v1/forms").await;
        assert_eq!(s, 200);
        assert_eq!(body.as_array().unwrap().len(), 10);
    }

    #[tokio::test]
    async fn missing_checklist_is_404_and_unknown_fields_are_422() {
        let app = TestApp::new().await;
        let worker = fl_employee(&app, "ana@test.dev").await;
        let (s, body) = app
            .get(&format!("/api/v1/workers/{worker}/onboarding"))
            .await;
        assert_eq!(s, 404, "{body}");
        let (s, body) = app
            .post(
                &format!("/api/v1/workers/{worker}/onboarding"),
                json!({ "start_date": "2026-05-04", "status": "complete" }),
            )
            .await;
        assert_eq!(s, 422, "{body}");
    }

    #[tokio::test]
    async fn form_completion_requires_attestation() {
        let app = TestApp::new().await;
        let worker = fl_employee(&app, "ana@test.dev").await;
        let (_, c) = app
            .post(
                &format!("/api/v1/workers/{worker}/onboarding"),
                json!({ "start_date": "2026-05-04" }),
            )
            .await;
        let w4 = c["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["key"] == "w4")
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();
        let answers = json!({
            "filing_status": "single", "multiple_jobs": false, "dependents_amount": 0,
            "other_income": 0, "deductions": 0, "extra_withholding": 0, "exempt": false
        });
        let (s, body) = app
            .post(
                &format!("/api/v1/onboarding-tasks/{w4}/complete"),
                json!({ "answers": answers }),
            )
            .await;
        assert_eq!(s, 422, "{body}");
        assert_eq!(body["error"]["fields"][0]["field"], "attest");

        let (s, body) = app
            .post(
                &format!("/api/v1/onboarding-tasks/{w4}/complete"),
                json!({ "answers": answers, "attest": true }),
            )
            .await;
        assert_eq!(s, 200, "{body}");
        assert_eq!(body["status"], "done");

        let (s, body) = app
            .get(&format!("/api/v1/onboarding-tasks/{w4}/answers"))
            .await;
        assert_eq!(s, 200);
        assert_eq!(body["filing_status"], "single");
    }

    #[tokio::test]
    async fn worker_portal_sees_own_checklist_but_not_employer_tasks() {
        let app = TestApp::new().await;
        let worker = fl_employee(&app, "ana@test.dev").await;
        let (_, c) = app
            .post(
                &format!("/api/v1/workers/{worker}/onboarding"),
                json!({ "start_date": "2026-05-04" }),
            )
            .await;
        let i9_2 = c["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["key"] == "i9_section2")
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();

        // A user linked to the worker record.
        let (s, u) = app
            .post(
                "/api/v1/users",
                json!({
                    "email": "worker-ana@test.dev", "display_name": "Ana",
                    "roles": ["employee"], "worker_id": worker
                }),
            )
            .await;
        assert_eq!(s, 201, "{u}");
        let (s, t) = app
            .post(
                "/api/v1/tokens",
                json!({ "user_id": u["id"], "name": "portal", "actor_type": "user" }),
            )
            .await;
        assert_eq!(s, 201, "{t}");
        let token = t["token"].as_str().unwrap().to_string();

        let (s, body) = app.get_as("/api/v1/me/onboarding", &token).await;
        assert_eq!(s, 200, "{body}");
        assert_eq!(body["worker_id"], worker);

        let (s, body) = app
            .post_as(
                &format!("/api/v1/onboarding-tasks/{i9_2}/complete"),
                &token,
                json!({ "answers": {} }),
            )
            .await;
        assert_eq!(s, 403, "{body}");
    }

    #[tokio::test]
    async fn managers_cannot_start_checklists_and_the_report_is_csv() {
        let app = TestApp::new().await;
        let worker = fl_employee(&app, "ana@test.dev").await;
        let manager = app.token_for(&["manager"]).await;
        let (s, body) = app
            .request(
                axum::http::Method::POST,
                &format!("/api/v1/workers/{worker}/onboarding"),
                &manager,
                Some(json!({ "start_date": "2026-05-04" })),
            )
            .await;
        assert_eq!(s, 403, "{body}");

        let (s, body) = app
            .get("/api/v1/onboarding/new-hire-report?state=FL&from=2026-01-01&to=2026-12-31")
            .await;
        assert_eq!(s, 200, "{body}");
        let text = body.as_str().unwrap_or_default();
        assert!(
            text.starts_with("employee_first_name,employee_last_name,ssn"),
            "{text}"
        );

        let (s, _) = app
            .get("/api/v1/onboarding/new-hire-report?state=ZZ&from=2026-01-01&to=2026-12-31")
            .await;
        assert_eq!(s, 422);
    }
}
