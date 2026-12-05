use axum::extract::{Query, State};
use axum::routing::get;
use axum::{Json, Router};
use hrms_store::audit::{self, AuditEntry, AuditQuery};

use crate::AppState;
use crate::error::ApiResult;
use crate::extract::Auth;

pub fn routes() -> Router<AppState> {
    Router::new().route("/audit", get(list))
}

async fn list(
    State(s): State<AppState>,
    Auth(a): Auth,
    Query(q): Query<AuditQuery>,
) -> ApiResult<Json<Vec<AuditEntry>>> {
    Ok(Json(audit::list(&s.store, &a, &q).await?))
}
