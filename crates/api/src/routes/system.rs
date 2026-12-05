//! Unauthenticated system information.
use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use serde::Serialize;

use crate::AppState;
use crate::error::ApiResult;

pub fn routes() -> Router<AppState> {
    Router::new().route("/version", get(version))
}

#[derive(Serialize)]
struct VersionInfo {
    /// Product version (semver), shared by every crate and the web app.
    version: &'static str,
    /// Latest applied database migration number.
    schema_version: i64,
}

async fn version(State(s): State<AppState>) -> ApiResult<Json<VersionInfo>> {
    let schema_version: i64 = sqlx::query_scalar(
        "SELECT COALESCE(MAX(version), 0) FROM _sqlx_migrations WHERE success = 1",
    )
    .fetch_one(&s.store.pool)
    .await
    .map_err(hrms_core::Error::internal)?;
    Ok(Json(VersionInfo {
        version: env!("CARGO_PKG_VERSION"),
        schema_version,
    }))
}

#[cfg(test)]
mod tests {
    use crate::testing::TestApp;

    #[tokio::test]
    async fn version_needs_no_sign_in() {
        let app = TestApp::new().await;
        let (status, body) = app.get_as("/api/v1/version", "").await;
        assert_eq!(status, 200);
        assert_eq!(body["version"], env!("CARGO_PKG_VERSION"));
        assert!(body["schema_version"].as_i64().unwrap() >= 7);
    }
}
