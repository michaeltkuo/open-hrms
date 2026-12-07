//! HR case routes (WP-503): case files, parties, entries and self-service intake. Thin handlers
//! over `hrms_store::cases`.
use axum::Router;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use hrms_core::cases::*;
use hrms_store::cases as store;
use serde::Deserialize;
use uuid::Uuid;

use crate::AppState;
use crate::error::ApiResult;
use crate::extract::{Auth, Json, Path, Query};

type Out<T> = ApiResult<axum::Json<T>>;
type Created<T> = ApiResult<(StatusCode, axum::Json<T>)>;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/cases", get(list_cases).post(create_case))
        // Static segment: axum matches `/cases/assignees` here before `/cases/{id}`.
        .route("/cases/assignees", get(list_assignees))
        .route("/cases/{id}", get(get_case).patch(update_case))
        .route("/cases/{id}/parties", get(list_parties).post(add_party))
        .route("/cases/{id}/entries", get(list_entries).post(add_entry))
        .route("/me/cases", get(my_cases).post(self_intake))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ListQuery {
    status: Option<CaseStatus>,
}

async fn list_cases(
    State(s): State<AppState>,
    Auth(a): Auth,
    Query(q): Query<ListQuery>,
) -> Out<Vec<Case>> {
    Ok(axum::Json(store::list_cases(&s.store, &a, q.status).await?))
}

async fn create_case(
    State(s): State<AppState>,
    Auth(a): Auth,
    Json(i): Json<NewCase>,
) -> Created<Case> {
    Ok((
        StatusCode::CREATED,
        axum::Json(store::create_case(&s.store, &a, i).await?),
    ))
}

async fn get_case(State(s): State<AppState>, Auth(a): Auth, Path(id): Path<Uuid>) -> Out<Case> {
    Ok(axum::Json(store::get_case(&s.store, &a, id).await?))
}

async fn update_case(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    Json(i): Json<UpdateCase>,
) -> Out<Case> {
    Ok(axum::Json(store::update_case(&s.store, &a, id, i).await?))
}

async fn add_party(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    Json(i): Json<NewCaseParty>,
) -> Created<CaseParty> {
    Ok((
        StatusCode::CREATED,
        axum::Json(store::add_party(&s.store, &a, id, i).await?),
    ))
}

async fn list_assignees(
    State(s): State<AppState>,
    Auth(a): Auth,
) -> Out<Vec<hrms_store::cases::CaseAssignee>> {
    Ok(axum::Json(store::list_assignees(&s.store, &a).await?))
}

async fn list_parties(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<Vec<CaseParty>> {
    Ok(axum::Json(store::list_parties(&s.store, &a, id).await?))
}

async fn list_entries(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<Vec<CaseEntry>> {
    Ok(axum::Json(store::list_entries(&s.store, &a, id).await?))
}

async fn add_entry(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    Json(i): Json<NewCaseEntry>,
) -> Created<CaseEntry> {
    Ok((
        StatusCode::CREATED,
        axum::Json(store::add_entry(&s.store, &a, id, i).await?),
    ))
}

async fn my_cases(State(s): State<AppState>, Auth(a): Auth) -> Out<Vec<MyCase>> {
    Ok(axum::Json(store::my_cases(&s.store, &a).await?))
}

async fn self_intake(
    State(s): State<AppState>,
    Auth(a): Auth,
    Json(i): Json<NewSelfCase>,
) -> Created<Case> {
    Ok((
        StatusCode::CREATED,
        axum::Json(store::self_intake(&s.store, &a, i).await?),
    ))
}

#[cfg(test)]
mod tests {
    use crate::testing::TestApp;
    use serde_json::{Value, json};

    /// A worker record under a fresh employer and location. Returns its id.
    async fn worker(app: &TestApp) -> String {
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
        let (s, w) = app
            .post(
                "/api/v1/workers",
                json!({
                    "legal_first_name": "Ada", "legal_last_name": "Lovelace",
                    "worker_type": "employee", "legal_employer_id": e["id"],
                    "home_location_id": l["id"], "flsa_status": "non_exempt"
                }),
            )
            .await;
        assert_eq!(s, 201, "{w}");
        w["id"].as_str().unwrap().to_string()
    }

    /// A signed-in person with the given roles, optionally linked to a worker.
    async fn person(app: &TestApp, roles: &[&str], worker_id: Option<&str>) -> String {
        let email = format!("{}@test.dev", hrms_core::ids::new_id());
        let (s, u) = app
            .post(
                "/api/v1/users",
                json!({ "email": email, "display_name": "P", "roles": roles, "worker_id": worker_id }),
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

    fn case_body(assigned: Vec<String>) -> Value {
        json!({
            "case_type": "complaint",
            "title": "Break room conflict",
            "summary": "Two employees disagree about the schedule",
            "intake_channel": "hr",
            "assigned_user_ids": assigned
        })
    }

    async fn open_case(app: &TestApp, assigned: Vec<String>) -> String {
        let (s, c) = app.post("/api/v1/cases", case_body(assigned)).await;
        assert_eq!(s, 201, "{c}");
        c["id"].as_str().unwrap().to_string()
    }

    #[tokio::test]
    async fn case_crud_over_http() {
        let app = TestApp::new().await;
        let (s, c) = app.post("/api/v1/cases", case_body(vec![])).await;
        assert_eq!(s, 201, "{c}");
        assert!(c["number"].as_str().unwrap().ends_with("-0001"));
        let id = c["id"].as_str().unwrap().to_string();

        let (s, got) = app.get(&format!("/api/v1/cases/{id}")).await;
        assert_eq!(s, 200);
        assert_eq!(got["status"], "open");

        let (s, list) = app.get("/api/v1/cases?status=open").await;
        assert_eq!(s, 200);
        assert_eq!(list.as_array().unwrap().len(), 1);

        let (s, body) = app
            .patch(
                &format!("/api/v1/cases/{id}"),
                json!({ "status": "closed" }),
            )
            .await;
        assert_eq!(s, 422, "{body}");
        assert_eq!(body["error"]["code"], "validation");
        assert_eq!(body["error"]["fields"][0]["field"], "outcome");

        let (s, closed) = app
            .patch(
                &format!("/api/v1/cases/{id}"),
                json!({ "status": "closed", "outcome": "Coaching completed" }),
            )
            .await;
        assert_eq!(s, 200, "{closed}");
        assert_eq!(closed["status"], "closed");
        assert_eq!(closed["outcome"], "Coaching completed");
    }

    #[tokio::test]
    async fn unknown_fields_and_bad_status_filters_are_rejected() {
        let app = TestApp::new().await;
        let mut body = case_body(vec![]);
        body["salary"] = json!(1);
        let (s, _) = app.post("/api/v1/cases", body).await;
        assert_ne!(s, 201);
        let (s, _) = app.get("/api/v1/cases?status=reopened").await;
        assert_ne!(s, 200);
    }

    #[tokio::test]
    async fn entries_and_parties_over_http() {
        let app = TestApp::new().await;
        let id = open_case(&app, vec![]).await;

        let (s, e) = app
            .post(
                &format!("/api/v1/cases/{id}/entries"),
                json!({ "kind": "note", "body": "Spoke with both parties" }),
            )
            .await;
        assert_eq!(s, 201, "{e}");
        let (s, forged) = app
            .post(
                &format!("/api/v1/cases/{id}/entries"),
                json!({ "kind": "outcome", "body": "Dismissed" }),
            )
            .await;
        assert_eq!(s, 422, "{forged}");

        let (s, entries) = app.get(&format!("/api/v1/cases/{id}/entries")).await;
        assert_eq!(s, 200);
        assert_eq!(entries.as_array().unwrap().len(), 1);

        let (s, p) = app
            .post(
                &format!("/api/v1/cases/{id}/parties"),
                json!({ "name": "Jordan Vendor", "role": "witness" }),
            )
            .await;
        assert_eq!(s, 201, "{p}");
        assert_eq!(p["role"], "witness");
    }

    #[tokio::test]
    async fn agents_are_refused_with_403() {
        let app = TestApp::new().await;
        let id = open_case(&app, vec![]).await;
        let (s, u) = app
            .post(
                "/api/v1/users",
                json!({ "email": "agent@test.dev", "display_name": "A", "roles": ["owner"] }),
            )
            .await;
        assert_eq!(s, 201, "{u}");
        let (s, t) = app
            .post(
                "/api/v1/tokens",
                json!({ "user_id": u["id"], "name": "claude", "actor_type": "agent" }),
            )
            .await;
        assert_eq!(s, 201, "{t}");
        let agent = t["token"].as_str().unwrap();
        let (s, _) = app.get_as("/api/v1/cases", agent).await;
        assert_eq!(s, 403);
        let (s, _) = app
            .post_as(
                &format!("/api/v1/cases/{id}/entries"),
                agent,
                json!({ "kind": "note", "body": "x" }),
            )
            .await;
        assert_eq!(s, 403);
    }

    #[tokio::test]
    async fn investigator_gets_404_for_unassigned_case() {
        let app = TestApp::new().await;
        let investigator = person(&app, &["investigator"], None).await;
        let (s, inv) = app.get_as("/api/v1/me", &investigator).await;
        assert_eq!(s, 200, "{inv}");
        let id = open_case(&app, vec![]).await;
        let (s, _) = app
            .get_as(&format!("/api/v1/cases/{id}"), &investigator)
            .await;
        assert_eq!(s, 404);
    }

    #[tokio::test]
    async fn self_intake_over_http() {
        let app = TestApp::new().await;
        let w = worker(&app).await;
        let reporter = person(&app, &["employee"], Some(&w)).await;

        let (s, c) = app
            .request(
                axum::http::Method::POST,
                "/api/v1/me/cases",
                &reporter,
                Some(json!({
                    "case_type": "workplace_injury",
                    "title": "Forklift near-miss",
                    "summary": "A pallet dropped beside my station"
                })),
            )
            .await;
        assert_eq!(s, 201, "{c}");
        assert_eq!(c["intake_channel"], "self");

        let (s, mine) = app.get_as("/api/v1/me/cases", &reporter).await;
        assert_eq!(s, 200);
        assert_eq!(mine.as_array().unwrap().len(), 1);
        assert!(mine[0].get("outcome").is_none());

        // A person without a worker record cannot self-report.
        let (s, _) = app
            .request(
                axum::http::Method::POST,
                "/api/v1/me/cases",
                &app.token,
                Some(json!({ "case_type": "other", "title": "t", "summary": "s" })),
            )
            .await;
        assert_eq!(s, 403);
    }

    #[tokio::test]
    async fn people_page_reads_over_http() {
        let app = TestApp::new().await;
        let w = worker(&app).await;
        let reporter = person(&app, &["employee"], Some(&w)).await;
        let id = open_case(&app, vec![]).await;

        // Parties: listed after one is added; employees are refused the case.
        let (s, p) = app
            .post(
                &format!("/api/v1/cases/{id}/parties"),
                json!({ "name": "Jordan Vendor", "role": "witness" }),
            )
            .await;
        assert_eq!(s, 201, "{p}");
        let (s, parties) = app.get(&format!("/api/v1/cases/{id}/parties")).await;
        assert_eq!(s, 200, "{parties}");
        assert_eq!(parties.as_array().unwrap().len(), 1);
        assert_eq!(parties[0]["name"], "Jordan Vendor");
        assert_eq!(parties[0]["role"], "witness");
        let (s, _) = app
            .get_as(&format!("/api/v1/cases/{id}/parties"), &reporter)
            .await;
        assert_eq!(s, 403);

        // Assignees: a static route, not parsed as a case id. The owner holds case access.
        let (s, people) = app.get("/api/v1/cases/assignees").await;
        assert_eq!(s, 200, "{people}");
        let people = people.as_array().unwrap();
        assert!(!people.is_empty());
        assert!(people.iter().all(|p| {
            p["id"].is_string() && p["display_name"].is_string() && p["email"].is_string()
        }));
        let (s, _) = app.get_as("/api/v1/cases/assignees", &reporter).await;
        assert_eq!(s, 403);

        // Training items: any linked worker may list the active ones; without a worker it is 403.
        let (s, item) = app
            .post(
                "/api/v1/training-items",
                json!({ "name": "Forklift", "kind": "certification" }),
            )
            .await;
        assert_eq!(s, 201, "{item}");
        let (s, items) = app.get_as("/api/v1/me/training-items", &reporter).await;
        assert_eq!(s, 200, "{items}");
        assert_eq!(
            items,
            json!([{ "id": item["id"], "name": "Forklift", "kind": "certification" }])
        );
        let (s, _) = app.get("/api/v1/me/training-items").await;
        assert_eq!(s, 403);
    }
}
