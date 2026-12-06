//! See docs/engineering/v0.3-v0.5-design.md (module `contractor_payments`). (scaffold stub)
use axum::Router;

use crate::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
}
