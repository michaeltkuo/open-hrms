//! Year-end center and 1099-NEC export (WP-408). Thin handlers over `hrms_store::year_end`.
use axum::Router;
use axum::extract::State;
use axum::http::header;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch, post};
use hrms_core::year_end::*;
use hrms_store::year_end as store;
use serde::Deserialize;
use uuid::Uuid;

use crate::AppState;
use crate::error::ApiResult;
use crate::extract::{Auth, Json, Path, Query};

type Out<T> = ApiResult<axum::Json<T>>;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/year-end/{year}", get(list_forms))
        .route("/year-end/{year}/prepare", post(prepare))
        .route("/year-end/{year}/summary", get(summary))
        .route("/year-end/{year}/1099-nec.csv", get(export_1099))
        .route("/year-end/forms/{id}", patch(set_status))
        .route("/me/tax-forms", get(my_tax_forms))
}

/// Query for the 1099 export: which legal employer's payer record to file under.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EmployerQuery {
    legal_employer_id: Uuid,
}

async fn prepare(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(year): Path<i32>,
    Json(i): Json<PrepareYearEnd>,
) -> Out<Vec<YearEndForm>> {
    Ok(axum::Json(store::prepare(&s.store, &a, year, i).await?))
}

async fn list_forms(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(year): Path<i32>,
    Query(f): Query<YearEndFilter>,
) -> Out<Vec<YearEndForm>> {
    Ok(axum::Json(store::list_forms(&s.store, &a, year, &f).await?))
}

async fn summary(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(year): Path<i32>,
) -> Out<YearEndSummary> {
    Ok(axum::Json(store::summary(&s.store, &a, year).await?))
}

async fn set_status(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    Json(i): Json<UpdateYearEndForm>,
) -> Out<YearEndForm> {
    Ok(axum::Json(store::set_status(&s.store, &a, id, i).await?))
}

async fn export_1099(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(year): Path<i32>,
    Query(q): Query<EmployerQuery>,
) -> ApiResult<Response> {
    let csv = store::export_1099_csv(&s.store, &a, year, q.legal_employer_id).await?;
    Ok(([(header::CONTENT_TYPE, "text/csv; charset=utf-8")], csv).into_response())
}

async fn my_tax_forms(State(s): State<AppState>, Auth(a): Auth) -> Out<Vec<YearEndForm>> {
    Ok(axum::Json(store::me_tax_forms(&s.store, &a).await?))
}

#[cfg(test)]
mod tests {
    use crate::testing::TestApp;
    use serde_json::{Value, json};

    async fn employer(app: &TestApp) -> String {
        let (s, b) = app
            .post(
                "/api/v1/legal-employers",
                json!({
                    "name": "Studio LLC", "ein": "12-3456789",
                    "address": { "line1": "1 Main St", "city": "Orlando", "state": "FL", "postal_code": "32801" }
                }),
            )
            .await;
        assert_eq!(s, 201, "{b}");
        b["id"].as_str().unwrap().to_string()
    }

    /// A contractor with a TIN and one ACH payment of $2,500 in 2026. Returns the worker id.
    async fn paid_contractor(app: &TestApp, employer_id: &str) -> String {
        let (s, w) = app
            .post(
                "/api/v1/workers",
                json!({
                    "legal_first_name": "Grace", "legal_last_name": "Hopper", "email": "grace@test.dev",
                    "worker_type": "contractor", "contractor_entity": "individual",
                    "legal_employer_id": employer_id
                }),
            )
            .await;
        assert_eq!(s, 201, "{w}");
        let id = w["id"].as_str().unwrap().to_string();
        let (s, b) = app
            .patch(
                &format!("/api/v1/workers/{id}/sensitive"),
                json!({ "tin": "123-45-6789", "tin_type": "ssn" }),
            )
            .await;
        assert_eq!(s, 200, "{b}");
        let (s, b) = app
            .post(
                "/api/v1/contractor-payments",
                json!({
                    "worker_id": id, "legal_employer_id": employer_id, "paid_on": "2026-02-02",
                    "amount": 250000, "method": "ach"
                }),
            )
            .await;
        assert_eq!(s, 201, "{b}");
        id
    }

    #[tokio::test]
    async fn prepare_then_list_and_summary() {
        let app = TestApp::new().await;
        let e = employer(&app).await;
        let c = paid_contractor(&app, &e).await;

        let (s, forms) = app
            .post(
                "/api/v1/year-end/2026/prepare",
                json!({ "legal_employer_id": e }),
            )
            .await;
        assert_eq!(s, 200, "{forms}");
        let forms = forms.as_array().unwrap();
        assert_eq!(forms.len(), 1);
        assert_eq!(forms[0]["kind"], "nec1099");
        assert_eq!(forms[0]["status"], "data_ready");
        assert_eq!(forms[0]["box1_or_wages"], 250000);
        assert_eq!(forms[0]["worker_id"], c);

        let (s, list) = app
            .get(&format!("/api/v1/year-end/2026?legal_employer_id={e}"))
            .await;
        assert_eq!(s, 200, "{list}");
        assert_eq!(list.as_array().unwrap().len(), 1);

        let (s, sum) = app.get("/api/v1/year-end/2026/summary").await;
        assert_eq!(s, 200, "{sum}");
        assert_eq!(sum["counts"][0]["count"], 1);
        assert_eq!(sum["totals"][0]["total"], 250000);
    }

    #[tokio::test]
    async fn export_is_csv_for_a_person_with_sensitive_read() {
        let app = TestApp::new().await;
        let e = employer(&app).await;
        paid_contractor(&app, &e).await;
        app.post(
            "/api/v1/year-end/2026/prepare",
            json!({ "legal_employer_id": e }),
        )
        .await;
        let (s, _) = app
            .get(&format!(
                "/api/v1/year-end/2026/1099-nec.csv?legal_employer_id={e}"
            ))
            .await;
        assert_eq!(s, 200);
    }

    #[tokio::test]
    async fn export_refused_without_sensitive_read() {
        let app = TestApp::new().await;
        let e = employer(&app).await;
        paid_contractor(&app, &e).await;
        let manager = app.token_for(&["manager"]).await;
        let (s, _) = app
            .get_as(
                &format!("/api/v1/year-end/2026/1099-nec.csv?legal_employer_id={e}"),
                &manager,
            )
            .await;
        assert_eq!(s, 403);
        let (s, _) = app
            .request(
                axum::http::Method::POST,
                "/api/v1/year-end/2026/prepare",
                &manager,
                Some(json!({ "legal_employer_id": e })),
            )
            .await;
        assert_eq!(s, 403);
    }

    #[tokio::test]
    async fn prepare_rejects_unknown_fields_and_bad_year() {
        let app = TestApp::new().await;
        let e = employer(&app).await;
        let (s, _) = app
            .post(
                "/api/v1/year-end/2026/prepare",
                json!({ "legal_employer_id": e, "extra": 1 }),
            )
            .await;
        assert!(s >= 400, "unknown field must be refused, got {s}");
        let (s, body): (u16, Value) = app
            .post(
                "/api/v1/year-end/1980/prepare",
                json!({ "legal_employer_id": e }),
            )
            .await;
        assert_eq!(s, 422, "{body}");
    }

    #[tokio::test]
    async fn my_tax_forms_is_empty_for_an_owner_without_a_worker() {
        let app = TestApp::new().await;
        let (s, b) = app.get("/api/v1/me/tax-forms").await;
        assert_eq!(s, 200, "{b}");
        assert_eq!(b, json!([]));
    }
}
