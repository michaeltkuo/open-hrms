//! WP-507: compliance dashboard (RPT-9). `GET /compliance` returns `{counts, items}`; `?format=csv`
//! returns the same items as CSV. Needs `OnboardingRead` or `ReportsRead`.
use axum::Router;
use axum::extract::State;
use axum::http::header;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use chrono::Utc;
use hrms_core::{Error, FieldError};
use hrms_store::compliance as store;
use serde::Deserialize;

use crate::AppState;
use crate::error::ApiResult;
use crate::extract::{Auth, Query};

pub fn routes() -> Router<AppState> {
    Router::new().route("/compliance", get(dashboard))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DashboardQuery {
    /// `json` (default) or `csv`.
    #[serde(default)]
    format: Option<String>,
}

/// The compliance dashboard, as JSON or CSV, judged on today's UTC date.
async fn dashboard(
    State(s): State<AppState>,
    Auth(a): Auth,
    Query(q): Query<DashboardQuery>,
) -> ApiResult<Response> {
    let report = store::report(&s.store, &a, Utc::now().date_naive()).await?;
    match q.format.as_deref() {
        None | Some("json") => Ok(axum::Json(report).into_response()),
        Some("csv") => Ok((
            [(header::CONTENT_TYPE, "text/csv; charset=utf-8")],
            hrms_core::compliance::to_csv(&report.items),
        )
            .into_response()),
        Some(_) => {
            Err(Error::Validation(vec![FieldError::new("format", "must be json or csv")]).into())
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::testing::TestApp;

    #[tokio::test]
    async fn empty_dashboard_json_and_csv() {
        let app = TestApp::new().await;
        let (s, body) = app.get("/api/v1/compliance").await;
        assert_eq!(s, 200, "{body}");
        assert_eq!(body["counts"]["overdue"], 0);
        assert_eq!(body["counts"]["due_soon"], 0);
        assert!(body["items"].as_array().unwrap().is_empty());

        let (s, body) = app.get("/api/v1/compliance?format=csv").await;
        assert_eq!(s, 200);
        // Not JSON, so the test client hands back the raw text.
        assert_eq!(
            body,
            serde_json::Value::String("kind,severity,worker,due_date,title,link\n".into())
        );
    }

    #[tokio::test]
    async fn bad_format_is_422_and_unknown_query_fields_too() {
        let app = TestApp::new().await;
        let (s, body) = app.get("/api/v1/compliance?format=pdf").await;
        assert_eq!(s, 422, "{body}");
        let (s, body) = app.get("/api/v1/compliance?sort=asc").await;
        assert_eq!(s, 422, "{body}");
    }

    #[tokio::test]
    async fn employees_are_forbidden_accountants_may_read() {
        let app = TestApp::new().await;
        let employee = app.token_for(&["employee"]).await;
        let (s, body) = app
            .request(
                axum::http::Method::GET,
                "/api/v1/compliance",
                &employee,
                None,
            )
            .await;
        assert_eq!(s, 403, "{body}");

        let accountant = app.token_for(&["accountant"]).await;
        let (s, body) = app
            .request(
                axum::http::Method::GET,
                "/api/v1/compliance",
                &accountant,
                None,
            )
            .await;
        assert_eq!(s, 200, "{body}");
    }
}
