//! Reports and the audit export (WP-506). Thin handlers over `hrms_store::reports`.
//! - `GET /reports/{name}?from&to&group_by&format` returns `{columns, rows}` JSON, or CSV with `format=csv`.
//! - `GET /reports/audit-export?worker_id&from&to` returns one JSON document (people only).
use axum::Router;
use axum::extract::State;
use axum::http::{HeaderValue, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use chrono::NaiveDate;
use hrms_core::reports::to_csv;
use hrms_core::{Error, FieldError};
use hrms_store::reports::{self as store, ReportQuery};
use serde::Deserialize;
use serde_json::Value;
use uuid::Uuid;

use crate::AppState;
use crate::error::{ApiError, ApiResult};
use crate::extract::{Auth, Path, Query};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/reports/audit-export", get(audit_export))
        .route("/reports/{name}", get(report))
}

#[derive(Debug, Deserialize)]
struct ReportParams {
    from: Option<NaiveDate>,
    to: Option<NaiveDate>,
    group_by: Option<String>,
    /// `json` (default) or `csv`.
    format: Option<String>,
}

#[derive(Debug, Deserialize)]
struct AuditParams {
    worker_id: Uuid,
    from: Option<NaiveDate>,
    to: Option<NaiveDate>,
}

/// Runs one report. The table is JSON by default and CSV with `format=csv`.
async fn report(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(name): Path<String>,
    Query(p): Query<ReportParams>,
) -> ApiResult<Response> {
    let csv = match p.format.as_deref() {
        None | Some("json") => false,
        Some("csv") => true,
        Some(_) => {
            return Err(ApiError(Error::Validation(vec![FieldError::new(
                "format",
                "must be json or csv",
            )])));
        }
    };
    let q = ReportQuery {
        from: p.from,
        to: p.to,
        group_by: p.group_by,
    };
    let table = store::run(&s.store, &a, &name, &q).await?;
    if csv {
        csv_response(to_csv(&table), &name)
    } else {
        Ok(axum::Json(table).into_response())
    }
}

/// The audit export for one worker. Requires `ReportsRead` and `AuditRead` and a person.
async fn audit_export(
    State(s): State<AppState>,
    Auth(a): Auth,
    Query(p): Query<AuditParams>,
) -> ApiResult<axum::Json<Value>> {
    let q = ReportQuery {
        from: p.from,
        to: p.to,
        group_by: None,
    };
    Ok(axum::Json(
        store::audit_export(&s.store, &a, p.worker_id, &q).await?,
    ))
}

fn csv_response(body: String, name: &str) -> ApiResult<Response> {
    let disposition = HeaderValue::from_str(&format!("attachment; filename=\"{name}.csv\""))
        .map_err(|e| ApiError(Error::internal(e)))?;
    let mut resp = body.into_response();
    let headers = resp.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/csv; charset=utf-8"),
    );
    headers.insert(header::CONTENT_DISPOSITION, disposition);
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    Ok(resp)
}

#[cfg(test)]
mod tests {
    use axum::http::{Method, Request};
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    use crate::router;
    use crate::testing::TestApp;

    #[tokio::test]
    async fn hours_returns_columns_and_rows() {
        let app = TestApp::new().await;
        let (s, body) = app
            .get("/api/v1/reports/hours?from=2026-01-01&to=2026-01-31")
            .await;
        assert_eq!(s, 200, "{body}");
        assert_eq!(
            body["columns"],
            serde_json::json!(["worker", "minutes", "hours", "gross_cents"])
        );
        assert_eq!(body["rows"], serde_json::json!([]));
    }

    #[tokio::test]
    async fn csv_format_sends_header_row_and_attachment() {
        let app = TestApp::new().await;
        let req = Request::builder()
            .method(Method::GET)
            .uri("/api/v1/reports/headcount?from=2026-01-01&to=2026-01-31&format=csv")
            .header("authorization", format!("Bearer {}", app.token))
            .body(axum::body::Body::empty())
            .unwrap();
        let resp = router(app.state.clone()).oneshot(req).await.unwrap();
        assert_eq!(resp.status(), 200);
        assert_eq!(
            resp.headers()[axum::http::header::CONTENT_TYPE],
            "text/csv; charset=utf-8"
        );
        assert_eq!(
            resp.headers()[axum::http::header::CONTENT_DISPOSITION],
            "attachment; filename=\"headcount.csv\""
        );
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(
            &bytes[..],
            b"month,headcount_start,headcount_end,hires,terminations,turnover_pct\n2026-01,0,0,0,0,\n"
        );
    }

    #[tokio::test]
    async fn unknown_report_is_not_found() {
        let app = TestApp::new().await;
        let (s, _) = app
            .get("/api/v1/reports/nope?from=2026-01-01&to=2026-01-31")
            .await;
        assert_eq!(s, 404);
    }

    #[tokio::test]
    async fn bad_input_is_unprocessable() {
        let app = TestApp::new().await;
        for path in [
            "/api/v1/reports/hours?to=2026-01-31",
            "/api/v1/reports/hours?from=2026-01-01",
            "/api/v1/reports/hours?from=2026-02-01&to=2026-01-31",
            "/api/v1/reports/hours?from=2026-01-01&to=2026-01-31&group_by=shift",
            "/api/v1/reports/hours?from=2026-01-01&to=2026-01-31&format=xml",
        ] {
            let (s, body) = app.get(path).await;
            assert_eq!(s, 422, "{path}: {body}");
            assert_eq!(body["error"]["code"], "validation", "{path}");
        }
    }

    #[tokio::test]
    async fn managers_cannot_run_reports() {
        let app = TestApp::new().await;
        let token = app.token_for(&["manager"]).await;
        let (s, body) = app
            .get_as(
                "/api/v1/reports/hours?from=2026-01-01&to=2026-01-31",
                &token,
            )
            .await;
        assert_eq!(s, 403, "{body}");
    }

    #[tokio::test]
    async fn accountants_can_run_reports() {
        let app = TestApp::new().await;
        let token = app.token_for(&["accountant"]).await;
        let (s, _) = app
            .get_as("/api/v1/reports/ytd-earnings?to=2026-12-31", &token)
            .await;
        assert_eq!(s, 200);
    }

    #[tokio::test]
    async fn audit_export_needs_audit_read_and_a_known_worker() {
        let app = TestApp::new().await;
        let accountant = app.token_for(&["accountant"]).await;
        let (s, _) = app
            .get_as(
                "/api/v1/reports/audit-export?worker_id=018f0000-0000-7000-8000-000000000000&from=2026-01-01&to=2026-01-31",
                &accountant,
            )
            .await;
        assert_eq!(s, 403);
        let (s, body) = app
            .get("/api/v1/reports/audit-export?worker_id=018f0000-0000-7000-8000-000000000000&from=2026-01-01&to=2026-01-31")
            .await;
        assert_eq!(s, 404, "{body}");
        let (s, _) = app
            .get("/api/v1/reports/audit-export?from=2026-01-01&to=2026-01-31")
            .await;
        assert!(s == 400 || s == 422, "missing worker_id gave {s}");
    }
}
