//! Worker routes (WP-103). Thin handlers over `hrms_store::workers`.
//! Bad query strings use the standard error shape, like request bodies do.
use axum::Router;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::get;
use hrms_core::Error;
use hrms_core::workers::{
    NewWorker, SensitiveData, SensitivePatch, UpdateWorkerProfile, Worker, WorkerFilter,
};
use hrms_store::workers as store;
use uuid::Uuid;

use crate::AppState;
use crate::error::ApiResult;
use crate::extract::{Auth, Json, PageQuery, Path, Query, paged_json};

type Out<T> = ApiResult<axum::Json<T>>;
type Created<T> = ApiResult<(StatusCode, axum::Json<T>)>;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/workers", get(list_workers).post(create_worker))
        .route("/workers/{id}", get(get_worker).patch(update_worker))
        .route(
            "/workers/{id}/sensitive",
            get(get_sensitive).put(set_sensitive).patch(set_sensitive),
        )
        .route("/me/worker", get(my_worker))
}

/// Workers, sorted by last name. `limit` (1..=1000, default 1000) and `offset` page the list; the
/// `X-Total-Count` header carries the total before paging.
async fn list_workers(
    State(s): State<AppState>,
    Auth(a): Auth,
    Query(f): Query<WorkerFilter>,
    Query(p): Query<PageQuery>,
) -> ApiResult<Response> {
    let (rows, total) = store::list_workers(&s.store, &a, &f, p.page(1000)?).await?;
    Ok(paged_json(rows, total))
}

async fn create_worker(
    State(s): State<AppState>,
    Auth(a): Auth,
    Json(i): Json<NewWorker>,
) -> Created<Worker> {
    Ok((
        StatusCode::CREATED,
        axum::Json(store::create_worker(&s.store, &a, i).await?),
    ))
}

async fn get_worker(State(s): State<AppState>, Auth(a): Auth, Path(id): Path<Uuid>) -> Out<Worker> {
    Ok(axum::Json(store::get_worker(&s.store, &a, id).await?))
}

async fn update_worker(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    Json(i): Json<UpdateWorkerProfile>,
) -> Out<Worker> {
    Ok(axum::Json(
        store::update_worker_profile(&s.store, &a, id, i).await?,
    ))
}

async fn get_sensitive(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<SensitiveData> {
    Ok(axum::Json(store::get_sensitive(&s.store, &a, id).await?))
}

/// Patches the sensitive data (PATCH, or PUT kept for the web UI): absent fields keep their value,
/// `null` clears one. Unknown keys such as `ssn` are rejected. Returns the worker, which carries
/// only `tin_last4`.
async fn set_sensitive(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    Json(i): Json<SensitivePatch>,
) -> Out<Worker> {
    Ok(axum::Json(store::set_sensitive(&s.store, &a, id, i).await?))
}

/// The caller's own worker record. 404 when the user is not linked to a worker.
async fn my_worker(State(s): State<AppState>, Auth(a): Auth) -> Out<Worker> {
    let id = a.worker_id.ok_or(Error::NotFound("worker"))?;
    Ok(axum::Json(store::get_worker(&s.store, &a, id).await?))
}

#[cfg(test)]
mod tests {
    use crate::testing::TestApp;
    use axum::http::Method;
    use serde_json::{Value, json};

    fn employer_body() -> Value {
        json!({
            "name": "Studio LLC", "ein": "12-3456789",
            "address": { "line1": "1 Main St", "city": "Orlando", "state": "FL", "postal_code": "32801" }
        })
    }

    fn employee_body(employer_id: &str) -> Value {
        json!({
            "legal_first_name": "Ada", "legal_last_name": "Lovelace",
            "email": "ada@example.com",
            "worker_type": "employee", "legal_employer_id": employer_id,
            "flsa_status": "non_exempt"
        })
    }

    /// Creates a legal employer through the API and returns its id.
    async fn employer(app: &TestApp) -> String {
        let (s, b) = app.post("/api/v1/legal-employers", employer_body()).await;
        assert_eq!(s, 201, "{b}");
        b["id"].as_str().unwrap().to_string()
    }

    /// Creates a worker through the API and returns its id.
    async fn worker(app: &TestApp, employer_id: &str, email: &str) -> String {
        let mut body = employee_body(employer_id);
        body["email"] = json!(email);
        let (s, b) = app.post("/api/v1/workers", body).await;
        assert_eq!(s, 201, "{b}");
        b["id"].as_str().unwrap().to_string()
    }

    #[tokio::test]
    async fn create_then_get_and_list() {
        let app = TestApp::new().await;
        let e = employer(&app).await;
        let (s, body) = app.post("/api/v1/workers", employee_body(&e)).await;
        assert_eq!(s, 201, "{body}");
        assert_eq!(body["status"], "candidate");
        assert_eq!(body["email"], "ada@example.com");
        let id = body["id"].as_str().unwrap().to_string();

        let (s, body) = app.get(&format!("/api/v1/workers/{id}")).await;
        assert_eq!(s, 200);
        assert_eq!(body["legal_last_name"], "Lovelace");

        let (s, body) = app.get("/api/v1/workers?q=love&status=candidate").await;
        assert_eq!(s, 200, "{body}");
        assert_eq!(body.as_array().unwrap().len(), 1);
        let (s, body) = app.get("/api/v1/workers?status=active").await;
        assert_eq!(s, 200);
        assert!(body.as_array().unwrap().is_empty());
    }

    #[tokio::test]
    async fn bad_create_is_422_and_duplicate_email_is_409() {
        let app = TestApp::new().await;
        let e = employer(&app).await;
        let mut bad = employee_body(&e);
        bad["flsa_status"] = Value::Null;
        let (s, body) = app.post("/api/v1/workers", bad).await;
        assert_eq!(s, 422, "{body}");
        assert_eq!(body["error"]["code"], "validation");
        assert_eq!(body["error"]["fields"][0]["field"], "flsa_status");

        worker(&app, &e, "dup@example.com").await;
        let (s, body) = app.post("/api/v1/workers", employee_body(&e)).await;
        assert_eq!(s, 201, "{body}");
        let mut dup = employee_body(&e);
        dup["email"] = json!("DUP@example.com");
        let (s, body) = app.post("/api/v1/workers", dup).await;
        assert_eq!(s, 409, "{body}");
        assert_eq!(body["error"]["code"], "conflict");
    }

    #[tokio::test]
    async fn create_must_start_as_candidate() {
        let app = TestApp::new().await;
        let e = employer(&app).await;
        let mut active = employee_body(&e);
        active["status"] = json!("active");
        let (s, body) = app.post("/api/v1/workers", active).await;
        assert_eq!(s, 422, "{body}");
        assert_eq!(body["error"]["code"], "validation");
        assert_eq!(body["error"]["fields"][0]["field"], "status");

        let mut ended = employee_body(&e);
        ended["end_date"] = json!("2026-03-01");
        let (s, body) = app.post("/api/v1/workers", ended).await;
        assert_eq!(s, 422, "{body}");
        assert_eq!(body["error"]["fields"][0]["field"], "end_date");

        let mut candidate = employee_body(&e);
        candidate["status"] = json!("candidate");
        let (s, body) = app.post("/api/v1/workers", candidate).await;
        assert_eq!(s, 201, "{body}");
    }

    #[tokio::test]
    async fn bad_query_string_uses_error_shape() {
        let app = TestApp::new().await;
        let (s, body) = app.get("/api/v1/workers?status=retired").await;
        assert_eq!(s, 422, "{body}");
        assert_eq!(body["error"]["code"], "validation");
    }

    #[tokio::test]
    async fn patch_profile_and_reject_employment_fields() {
        let app = TestApp::new().await;
        let e = employer(&app).await;
        let id = worker(&app, &e, "ada@example.com").await;
        let path = format!("/api/v1/workers/{id}");

        let (s, body) = app.patch(&path, json!({ "status": "active" })).await;
        assert_eq!(s, 422, "{body}");
        assert_eq!(body["error"]["code"], "validation");

        let (s, body) = app
            .patch(&path, json!({ "worker_type": "contractor" }))
            .await;
        assert_eq!(s, 422, "{body}");

        let (s, body) = app
            .patch(
                &path,
                json!({ "phone": "555-0100", "preferred_name": "Countess" }),
            )
            .await;
        assert_eq!(s, 200, "{body}");
        assert_eq!(body["phone"], "555-0100");
        assert_eq!(body["status"], "candidate");

        let (s, body) = app.patch(&path, json!({ "phone": null })).await;
        assert_eq!(s, 200, "{body}");
        assert!(body["phone"].is_null());
    }

    #[tokio::test]
    async fn sensitive_endpoints_and_permissions() {
        let app = TestApp::new().await;
        let e = employer(&app).await;
        let id = worker(&app, &e, "ada@example.com").await;
        let path = format!("/api/v1/workers/{id}/sensitive");
        let payload = json!({
            "tin": "123-45-6789", "tin_type": "ssn", "date_of_birth": "1990-04-12",
            "bank_routing": "011000015", "bank_account": "123456789"
        });

        let (s, body) = app
            .request(Method::PUT, &path, &app.token, Some(payload.clone()))
            .await;
        assert_eq!(s, 200, "{body}");
        assert_eq!(body["tin_last4"], "6789");
        assert!(!body.to_string().contains("123-45"));

        let (s, body) = app.get(&path).await;
        assert_eq!(s, 200);
        assert_eq!(body, payload);

        let manager = app.token_for(&["manager"]).await;
        let (s, _) = app.get_as(&path, &manager).await;
        assert_eq!(s, 403);
        let (s, _) = app
            .request(Method::PUT, &path, &manager, Some(payload.clone()))
            .await;
        assert_eq!(s, 403);

        let (s, body) = app
            .request(
                Method::PUT,
                &path,
                &app.token,
                Some(json!({ "tin": "123-45-6789", "tin_type": "ein" })),
            )
            .await;
        assert_eq!(s, 422, "{body}");
        assert_eq!(body["error"]["fields"][0]["field"], "tin");
    }

    #[tokio::test]
    async fn employee_sees_self_and_me_worker_resolves() {
        let app = TestApp::new().await;
        let e = employer(&app).await;
        let mine = worker(&app, &e, "me@example.com").await;
        let theirs = worker(&app, &e, "them@example.com").await;

        // Not linked to a worker yet: 404.
        let (s, body) = app.get("/api/v1/me/worker").await;
        assert_eq!(s, 404, "{body}");

        let (s, user) = app
            .post(
                "/api/v1/users",
                json!({ "email": "me-login@test.dev", "display_name": "Me",
                        "roles": ["employee"], "worker_id": mine }),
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

        let (s, body) = app.get_as("/api/v1/me/worker", &employee).await;
        assert_eq!(s, 200, "{body}");
        assert_eq!(body["id"], mine);

        let (s, body) = app
            .get_as(&format!("/api/v1/workers/{mine}"), &employee)
            .await;
        assert_eq!(s, 200, "{body}");
        let (s, _) = app
            .get_as(&format!("/api/v1/workers/{theirs}"), &employee)
            .await;
        assert_eq!(s, 403);
        let (s, _) = app.get_as("/api/v1/workers", &employee).await;
        assert_eq!(s, 403);
    }

    #[tokio::test]
    async fn sensitive_patch_keeps_absent_fields() {
        let app = TestApp::new().await;
        let e = employer(&app).await;
        let id = worker(&app, &e, "ada@example.com").await;
        let path = format!("/api/v1/workers/{id}/sensitive");
        let (s, body) = app
            .request(
                Method::PUT,
                &path,
                &app.token,
                Some(json!({
                    "tin": "123-45-6789", "tin_type": "ssn", "date_of_birth": "1990-04-12"
                })),
            )
            .await;
        assert_eq!(s, 200, "{body}");

        // PATCH with only the bank fields keeps the TIN and the date of birth.
        let (s, body) = app
            .request(
                Method::PATCH,
                &path,
                &app.token,
                Some(json!({ "bank_account": "123456789", "bank_routing": "011000015" })),
            )
            .await;
        assert_eq!(s, 200, "{body}");
        let (s, body) = app.get(&path).await;
        assert_eq!(s, 200);
        assert_eq!(body["tin"], "123-45-6789");
        assert_eq!(body["tin_type"], "ssn");
        assert_eq!(body["date_of_birth"], "1990-04-12");
        assert_eq!(body["bank_account"], "123456789");

        // Unknown keys are rejected.
        let (s, body) = app
            .request(
                Method::PATCH,
                &path,
                &app.token,
                Some(json!({ "ssn": "123" })),
            )
            .await;
        assert_eq!(s, 422, "{body}");

        // A TIN type with no TIN, on a worker that has none: 422.
        let other = worker(&app, &e, "grace@example.com").await;
        let (s, body) = app
            .request(
                Method::PATCH,
                &format!("/api/v1/workers/{other}/sensitive"),
                &app.token,
                Some(json!({ "tin_type": "ssn" })),
            )
            .await;
        assert_eq!(s, 422, "{body}");
        assert_eq!(body["error"]["fields"][0]["field"], "tin_type");
    }

    #[tokio::test]
    async fn custom_field_patch_keeps_others_and_round_trips() {
        let app = TestApp::new().await;
        let e = employer(&app).await;
        let (s, badge) = app
            .post(
                "/api/v1/custom-fields",
                json!({ "entity": "worker", "key": "badge", "label": "Badge", "field_type": "text" }),
            )
            .await;
        assert_eq!(s, 201, "{badge}");
        let (s, shirt) = app
            .post(
                "/api/v1/custom-fields",
                json!({ "entity": "worker", "key": "shirt", "label": "Shirt", "field_type": "text" }),
            )
            .await;
        assert_eq!(s, 201, "{shirt}");
        let shirt_id = shirt["id"].as_str().unwrap().to_string();
        let mut body = employee_body(&e);
        body["custom_fields"] = json!({ "badge": "A1", "shirt": "M" });
        let (s, created) = app.post("/api/v1/workers", body).await;
        assert_eq!(s, 201, "{created}");
        let path = format!("/api/v1/workers/{}", created["id"].as_str().unwrap());

        // One key changes; the other stays.
        let (s, body) = app
            .patch(&path, json!({ "custom_fields": { "shirt": "L" } }))
            .await;
        assert_eq!(s, 200, "{body}");
        assert_eq!(
            body["custom_fields"],
            json!({ "badge": "A1", "shirt": "L" })
        );

        // Deactivate shirt, then GET-then-PATCH the same values: 200.
        let (s, body) = app
            .patch(
                &format!("/api/v1/custom-fields/{shirt_id}"),
                json!({ "active": false }),
            )
            .await;
        assert_eq!(s, 200, "{body}");
        let (s, got) = app.get(&path).await;
        assert_eq!(s, 200, "{got}");
        let (s, body) = app
            .patch(
                &path,
                json!({ "custom_fields": { "badge": "B2", "shirt": got["custom_fields"]["shirt"] } }),
            )
            .await;
        assert_eq!(s, 200, "{body}");
        assert_eq!(body["custom_fields"]["badge"], "B2");
        assert_eq!(body["custom_fields"]["shirt"], "L");

        // Changing the inactive field is rejected.
        let (s, body) = app
            .patch(&path, json!({ "custom_fields": { "shirt": "XL" } }))
            .await;
        assert_eq!(s, 422, "{body}");
        assert_eq!(body["error"]["fields"][0]["field"], "custom_fields.shirt");
    }

    #[tokio::test]
    async fn unknown_worker_is_404() {
        let app = TestApp::new().await;
        let (s, body) = app
            .get(&format!("/api/v1/workers/{}", hrms_core::ids::new_id()))
            .await;
        assert_eq!(s, 404, "{body}");
        assert_eq!(body["error"]["code"], "not_found");
    }

    /// GET with the response headers, through the router (TestApp only returns the body).
    async fn get_with_headers(app: &TestApp, path: &str) -> (u16, axum::http::HeaderMap, Value) {
        use axum::body::Body;
        use axum::http::Request;
        use http_body_util::BodyExt;
        use tower::ServiceExt;
        let req = Request::builder()
            .method(Method::GET)
            .uri(path)
            .header("authorization", format!("Bearer {}", app.token))
            .body(Body::empty())
            .unwrap();
        let resp = crate::router(app.state.clone()).oneshot(req).await.unwrap();
        let status = resp.status().as_u16();
        let headers = resp.headers().clone();
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            headers,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    #[tokio::test]
    async fn bad_path_and_paging_values_are_422_and_limit_pages() {
        let app = TestApp::new().await;
        let (s, body) = app.get("/api/v1/workers/not-a-uuid").await;
        assert_eq!(s, 422, "{body}");
        assert_eq!(body["error"]["code"], "validation");
        assert_eq!(body["error"]["fields"][0]["field"], "_path");

        let (s, body) = app.get("/api/v1/workers?limit=-5").await;
        assert_eq!(s, 422, "{body}");
        assert_eq!(body["error"]["fields"][0]["field"], "limit");
        let (s, body) = app.get("/api/v1/workers?limit=1001").await;
        assert_eq!(s, 422, "{body}");
        let (s, body) = app.get("/api/v1/workers?offset=-1").await;
        assert_eq!(s, 422, "{body}");
        assert_eq!(body["error"]["fields"][0]["field"], "offset");

        let e = employer(&app).await;
        worker(&app, &e, "ada@example.com").await;
        worker(&app, &e, "grace@example.com").await;
        let (s, headers, body) = get_with_headers(&app, "/api/v1/workers?limit=2").await;
        assert_eq!(s, 200, "{body}");
        assert_eq!(body.as_array().unwrap().len(), 2);
        assert_eq!(headers["x-total-count"], "2");
        let (s, headers, body) = get_with_headers(&app, "/api/v1/workers?limit=1&offset=1").await;
        assert_eq!(s, 200, "{body}");
        assert_eq!(body.as_array().unwrap().len(), 1);
        assert_eq!(headers["x-total-count"], "2");
    }
}
