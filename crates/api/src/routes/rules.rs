//! WP-201: read-only jurisdiction rules (PRD ONB-6, ONB-8, ONB-9, ONB-10, OFR-9).
//! Every route requires `OrgRead`. The rules are static data, so no store is touched.
use axum::Router;
use axum::extract::Query;
use axum::extract::rejection::QueryRejection;
use axum::routing::get;
use chrono::{NaiveDate, Utc};
use hrms_core::auth::Permission;
use hrms_core::rules::{self, Jurisdiction, MinimumWage, Requirement};
use hrms_core::workers::WorkerType;
use hrms_core::{Error, FieldError};
use serde::Deserialize;

use crate::AppState;
use crate::error::{ApiError, ApiResult};
use crate::extract::Auth;

type Out<T> = ApiResult<axum::Json<T>>;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/rules/minimum-wage", get(minimum_wage))
        .route("/rules/onboarding", get(onboarding))
        .route("/rules/jurisdictions", get(jurisdictions))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct MinimumWageQuery {
    state: String,
    /// Defaults to today (UTC).
    date: Option<NaiveDate>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct OnboardingQuery {
    worker_type: WorkerType,
    state: String,
    employee_count: u32,
}

fn query_error(e: QueryRejection) -> ApiError {
    ApiError(Error::Validation(vec![FieldError::new(
        "_query",
        e.body_text(),
    )]))
}

async fn minimum_wage(
    Auth(a): Auth,
    q: Result<Query<MinimumWageQuery>, QueryRejection>,
) -> Out<MinimumWage> {
    a.require(Permission::OrgRead)?;
    let Query(q) = q.map_err(query_error)?;
    let on = q.date.unwrap_or_else(|| Utc::now().date_naive());
    Ok(axum::Json(rules::minimum_wage(&q.state, on)))
}

async fn onboarding(
    Auth(a): Auth,
    q: Result<Query<OnboardingQuery>, QueryRejection>,
) -> Out<Vec<Requirement>> {
    a.require(Permission::OrgRead)?;
    let Query(q) = q.map_err(query_error)?;
    Ok(axum::Json(rules::onboarding_requirements(
        q.worker_type,
        &q.state,
        q.employee_count,
    )))
}

async fn jurisdictions(Auth(a): Auth) -> Out<Vec<&'static Jurisdiction>> {
    a.require(Permission::OrgRead)?;
    Ok(axum::Json(rules::jurisdictions().to_vec()))
}

#[cfg(test)]
mod tests {
    use crate::testing::TestApp;

    #[tokio::test]
    async fn minimum_wage_over_http() {
        let app = TestApp::new().await;
        let (status, body) = app
            .get("/api/v1/rules/minimum-wage?state=FL&date=2026-09-29")
            .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["cents"], 1400);
        assert_eq!(body["tipped_cents"], 1098);
        assert_eq!(body["effective"], "2025-09-30");

        let (status, body) = app
            .get("/api/v1/rules/minimum-wage?state=GA&date=2026-10-01")
            .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["cents"], 725);
    }

    #[tokio::test]
    async fn minimum_wage_requires_state() {
        let app = TestApp::new().await;
        let (status, body) = app.get("/api/v1/rules/minimum-wage?date=2026-10-01").await;
        assert_eq!(status, 422, "{body}");
    }

    #[tokio::test]
    async fn onboarding_over_http() {
        let app = TestApp::new().await;
        let (status, body) = app
            .get("/api/v1/rules/onboarding?worker_type=employee&state=GA&employee_count=12")
            .await;
        assert_eq!(status, 200, "{body}");
        let keys: Vec<&str> = body
            .as_array()
            .expect("array")
            .iter()
            .map(|r| r["key"].as_str().expect("key"))
            .collect();
        assert!(keys.contains(&"g4"));
        assert!(keys.contains(&"everify"));
        assert!(keys.contains(&"new_hire_report"));
    }

    #[tokio::test]
    async fn jurisdictions_over_http() {
        let app = TestApp::new().await;
        let (status, body) = app.get("/api/v1/rules/jurisdictions").await;
        assert_eq!(status, 200, "{body}");
        let codes: Vec<&str> = body
            .as_array()
            .expect("array")
            .iter()
            .map(|j| j["code"].as_str().expect("code"))
            .collect();
        assert_eq!(codes, ["US", "FL", "GA"]);
    }

    #[tokio::test]
    async fn rules_require_org_read() {
        let app = TestApp::new().await;
        // Investigator is the one access role not granted OrgRead.
        let token = app.token_for(&["investigator"]).await;
        let (status, body) = app.get_as("/api/v1/rules/jurisdictions", &token).await;
        assert_eq!(status, 403, "{body}");
    }
}
