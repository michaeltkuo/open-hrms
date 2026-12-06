//! WP-210 (public offer links; WP-203 keeps its public routes in accounts.rs). (v0.2 scaffold stub)
use axum::Router;

use crate::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
}
