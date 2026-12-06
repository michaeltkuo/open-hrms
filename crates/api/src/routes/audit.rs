use axum::Router;
use axum::extract::State;
use axum::response::Response;
use axum::routing::get;
use hrms_store::audit::{self, AuditQuery};

use crate::AppState;
use crate::error::ApiResult;
use crate::extract::{Auth, PageQuery, Query, paged_json};

pub fn routes() -> Router<AppState> {
    Router::new().route("/audit", get(list))
}

/// Newest first. `limit` (1..=1000, default 200) and `offset` page the list; `X-Total-Count`
/// carries the total before paging.
async fn list(
    State(s): State<AppState>,
    Auth(a): Auth,
    Query(q): Query<AuditQuery>,
    Query(p): Query<PageQuery>,
) -> ApiResult<Response> {
    let (rows, total) = audit::list_page(&s.store, &a, &q, p.page(200)?).await?;
    Ok(paged_json(rows, total))
}
