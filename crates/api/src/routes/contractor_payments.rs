//! Contractor payments (WP-407). Thin handlers over `hrms_store::contractor_payments`.
use axum::Router;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use hrms_core::contractor_payments::*;
use hrms_store::contractor_payments as store;
use uuid::Uuid;

use crate::AppState;
use crate::error::ApiResult;
use crate::extract::{Auth, Json, Path, Query};

type Out<T> = ApiResult<axum::Json<T>>;
type Created<T> = ApiResult<(StatusCode, axum::Json<T>)>;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/contractor-payments",
            get(list_payments).post(record_payment),
        )
        .route("/contractor-payments/{id}", get(get_payment))
        .route("/contractor-payments/{id}/void", post(void_payment))
        .route("/me/payments", get(my_payments))
}

async fn list_payments(
    State(s): State<AppState>,
    Auth(a): Auth,
    Query(f): Query<ContractorPaymentFilter>,
) -> Out<Vec<ContractorPayment>> {
    Ok(axum::Json(
        store::list_contractor_payments(&s.store, &a, &f).await?,
    ))
}

async fn my_payments(
    State(s): State<AppState>,
    Auth(a): Auth,
    Query(f): Query<ContractorPaymentFilter>,
) -> Out<Vec<ContractorPayment>> {
    Ok(axum::Json(
        store::list_my_contractor_payments(&s.store, &a, &f).await?,
    ))
}

async fn record_payment(
    State(s): State<AppState>,
    Auth(a): Auth,
    Json(i): Json<NewContractorPayment>,
) -> Created<ContractorPayment> {
    Ok((
        StatusCode::CREATED,
        axum::Json(store::record_contractor_payment(&s.store, &a, i).await?),
    ))
}

async fn get_payment(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<ContractorPayment> {
    Ok(axum::Json(
        store::get_contractor_payment(&s.store, &a, id).await?,
    ))
}

async fn void_payment(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    Json(i): Json<VoidContractorPayment>,
) -> Out<ContractorPayment> {
    Ok(axum::Json(
        store::void_contractor_payment(&s.store, &a, id, i).await?,
    ))
}

#[cfg(test)]
mod tests {
    use crate::testing::TestApp;
    use serde_json::{Value, json};

    fn employer_body() -> Value {
        json!({
            "name": "Studio LLC", "ein": "12-3456789",
            "address": { "line1": "1 Main St", "city": "Orlando", "state": "FL", "postal_code": "32801" }
        })
    }

    async fn employer(app: &TestApp) -> String {
        let (s, b) = app.post("/api/v1/legal-employers", employer_body()).await;
        assert_eq!(s, 201, "{b}");
        b["id"].as_str().unwrap().to_string()
    }

    /// Creates a worker of the given type through the API and returns its id.
    async fn worker(app: &TestApp, employer_id: &str, worker_type: &str, email: &str) -> String {
        let body = if worker_type == "contractor" {
            json!({
                "legal_first_name": "Grace", "legal_last_name": "Hopper", "email": email,
                "worker_type": "contractor", "contractor_entity": "individual",
                "legal_employer_id": employer_id
            })
        } else {
            json!({
                "legal_first_name": "Ada", "legal_last_name": "Lovelace", "email": email,
                "worker_type": "employee", "legal_employer_id": employer_id,
                "flsa_status": "non_exempt"
            })
        };
        let (s, b) = app.post("/api/v1/workers", body).await;
        assert_eq!(s, 201, "{b}");
        b["id"].as_str().unwrap().to_string()
    }

    /// A user linked to `worker_id` with the given access roles; returns its token.
    async fn token_for_worker(app: &TestApp, worker_id: &str, roles: &[&str]) -> String {
        let email = format!("{}@test.dev", hrms_core::ids::new_id());
        let (s, u) = app
            .post(
                "/api/v1/users",
                json!({ "email": email, "display_name": "U", "roles": roles, "worker_id": worker_id }),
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

    fn yesterday() -> String {
        (chrono::Utc::now().date_naive() - chrono::Duration::days(1)).to_string()
    }

    /// Submits a 4-hour work log for the contractor and approves it as the owner. Returns the log id.
    async fn approved_log(app: &TestApp, worker_id: &str) -> String {
        let (s, log) = app
            .post(
                "/api/v1/work-logs",
                json!({
                    "worker_id": worker_id, "work_date": yesterday(),
                    "description": "Mural install", "minutes": 240
                }),
            )
            .await;
        assert_eq!(s, 201, "{log}");
        let id = log["id"].as_str().unwrap().to_string();
        let (s, b) = app
            .post(&format!("/api/v1/work-logs/{id}/approve"), json!({}))
            .await;
        assert_eq!(s, 200, "{b}");
        id
    }

    fn payment_body(worker_id: &str, employer_id: &str) -> Value {
        json!({
            "worker_id": worker_id, "legal_employer_id": employer_id,
            "paid_on": yesterday(), "amount": 50000, "method": "ach"
        })
    }

    #[tokio::test]
    async fn employee_cannot_be_paid_422() {
        let app = TestApp::new().await;
        let e = employer(&app).await;
        let emp = worker(&app, &e, "employee", "ada@example.com").await;
        let (status, body) = app
            .post("/api/v1/contractor-payments", payment_body(&emp, &e))
            .await;
        assert_eq!(status, 422, "{body}");
        assert_eq!(body["error"]["code"], "validation");
        assert_eq!(body["error"]["fields"][0]["field"], "worker_id");
    }

    #[tokio::test]
    async fn record_201_marks_logs_paid_and_card_is_not_reportable() {
        let app = TestApp::new().await;
        let e = employer(&app).await;
        let c = worker(&app, &e, "contractor", "grace@example.com").await;
        let log = approved_log(&app, &c).await;

        let mut body = payment_body(&c, &e);
        body["work_log_ids"] = json!([log]);
        body["reference"] = json!("CHK-1042");
        let (status, p) = app.post("/api/v1/contractor-payments", body).await;
        assert_eq!(status, 201, "{p}");
        assert_eq!(p["reportable_1099"], true);
        assert_eq!(p["voided"], false);
        assert_eq!(p["amount"], 50000);
        let pid = p["id"].as_str().unwrap().to_string();

        let (_, l) = app.get(&format!("/api/v1/work-logs/{log}")).await;
        assert_eq!(l["status"], "paid");
        assert_eq!(l["payment_id"], pid.as_str());

        let (status, card) = app
            .post(
                "/api/v1/contractor-payments",
                json!({
                    "worker_id": c, "legal_employer_id": e, "paid_on": yesterday(),
                    "amount": 1000, "method": "card", "reportable_1099": true
                }),
            )
            .await;
        assert_eq!(status, 201, "{card}");
        assert_eq!(card["reportable_1099"], false);
    }

    #[tokio::test]
    async fn unapproved_work_log_is_422() {
        let app = TestApp::new().await;
        let e = employer(&app).await;
        let c = worker(&app, &e, "contractor", "grace@example.com").await;
        let (_, log) = app
            .post(
                "/api/v1/work-logs",
                json!({ "worker_id": c, "work_date": yesterday(), "description": "x", "minutes": 60 }),
            )
            .await;
        let mut body = payment_body(&c, &e);
        body["work_log_ids"] = json!([log["id"]]);
        let (status, b) = app.post("/api/v1/contractor-payments", body).await;
        assert_eq!(status, 422, "{b}");
        assert_eq!(b["error"]["fields"][0]["field"], "work_log_ids");
    }

    #[tokio::test]
    async fn future_date_unknown_field_and_bad_amount_are_422() {
        let app = TestApp::new().await;
        let e = employer(&app).await;
        let c = worker(&app, &e, "contractor", "grace@example.com").await;
        let far = (chrono::Utc::now().date_naive() + chrono::Duration::days(30)).to_string();
        let mut body = payment_body(&c, &e);
        body["paid_on"] = json!(far);
        let (status, b) = app.post("/api/v1/contractor-payments", body).await;
        assert_eq!(status, 422, "{b}");
        assert_eq!(b["error"]["fields"][0]["field"], "paid_on");

        let mut body = payment_body(&c, &e);
        body["bogus"] = json!(1);
        let (status, b) = app.post("/api/v1/contractor-payments", body).await;
        assert_eq!(status, 422, "{b}");

        let mut body = payment_body(&c, &e);
        body["amount"] = json!(0);
        let (status, b) = app.post("/api/v1/contractor-payments", body).await;
        assert_eq!(status, 422, "{b}");
        assert_eq!(b["error"]["fields"][0]["field"], "amount");
    }

    #[tokio::test]
    async fn accountant_reads_but_cannot_record_or_void() {
        let app = TestApp::new().await;
        let e = employer(&app).await;
        let c = worker(&app, &e, "contractor", "grace@example.com").await;
        let (_, p) = app
            .post("/api/v1/contractor-payments", payment_body(&c, &e))
            .await;
        let pid = p["id"].as_str().unwrap().to_string();
        let accountant = app.token_for(&["accountant"]).await;

        let (status, body) = app
            .post_as(
                "/api/v1/contractor-payments",
                &accountant,
                payment_body(&c, &e),
            )
            .await;
        assert_eq!(status, 403, "{body}");

        let (status, body) = app
            .post_as(
                &format!("/api/v1/contractor-payments/{pid}/void"),
                &accountant,
                json!({ "reason": "x" }),
            )
            .await;
        assert_eq!(status, 403, "{body}");

        let (status, list) = app.get_as("/api/v1/contractor-payments", &accountant).await;
        assert_eq!(status, 200, "{list}");
        assert_eq!(list.as_array().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn contractor_sees_own_payments_only() {
        let app = TestApp::new().await;
        let e = employer(&app).await;
        let c1 = worker(&app, &e, "contractor", "grace@example.com").await;
        let c2 = worker(&app, &e, "contractor", "joan@example.com").await;
        let t1 = token_for_worker(&app, &c1, &["contractor"]).await;
        let (_, mine) = app
            .post("/api/v1/contractor-payments", payment_body(&c1, &e))
            .await;
        let (_, theirs) = app
            .post("/api/v1/contractor-payments", payment_body(&c2, &e))
            .await;
        let mine_id = mine["id"].as_str().unwrap().to_string();
        let theirs_id = theirs["id"].as_str().unwrap().to_string();

        let (status, list) = app.get_as("/api/v1/me/payments", &t1).await;
        assert_eq!(status, 200, "{list}");
        assert_eq!(list.as_array().unwrap().len(), 1);
        assert_eq!(list[0]["id"], mine_id.as_str());

        let (status, body) = app
            .get_as(&format!("/api/v1/contractor-payments/{mine_id}"), &t1)
            .await;
        assert_eq!(status, 200, "{body}");
        let (status, body) = app
            .get_as(&format!("/api/v1/contractor-payments/{theirs_id}"), &t1)
            .await;
        assert_eq!(status, 403, "{body}");
        let (status, body) = app
            .get_as(&format!("/api/v1/contractor-payments?worker_id={c2}"), &t1)
            .await;
        assert_eq!(status, 403, "{body}");
    }

    #[tokio::test]
    async fn void_needs_reason_then_once_then_409() {
        let app = TestApp::new().await;
        let e = employer(&app).await;
        let c = worker(&app, &e, "contractor", "grace@example.com").await;
        let (_, p) = app
            .post("/api/v1/contractor-payments", payment_body(&c, &e))
            .await;
        let pid = p["id"].as_str().unwrap().to_string();
        let path = format!("/api/v1/contractor-payments/{pid}/void");

        let (status, body) = app.post(&path, json!({})).await;
        assert_eq!(status, 422, "{body}");
        assert_eq!(body["error"]["fields"][0]["field"], "reason");

        let (status, body) = app.post(&path, json!({ "reason": "Entered twice" })).await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["voided"], true);
        assert_eq!(body["void_reason"], "Entered twice");

        let (status, body) = app.post(&path, json!({ "reason": "again" })).await;
        assert_eq!(status, 409, "{body}");
        assert_eq!(body["error"]["code"], "conflict");
    }

    #[tokio::test]
    async fn unknown_payment_404_bad_query_422_and_bad_token_401() {
        let app = TestApp::new().await;
        let (status, _) = app
            .get(&format!(
                "/api/v1/contractor-payments/{}",
                hrms_core::ids::new_id()
            ))
            .await;
        assert_eq!(status, 404);
        let (status, body) = app.get("/api/v1/contractor-payments?status=paid").await;
        assert_eq!(status, 422, "{body}");
        let (status, _) = app.get_as("/api/v1/contractor-payments", "hrms_bad").await;
        assert_eq!(status, 401);
    }
}
