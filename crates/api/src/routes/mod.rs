//! One file per domain area. Each exposes `pub fn routes() -> Router<AppState>`
//! with paths relative to `/api/v1`. Register new modules in `all()`.
use axum::Router;

use crate::AppState;

pub mod audit;
pub mod auth;
pub mod custom_fields;
pub mod departments; // WP-102
pub mod organization; // WP-000 reference slice
pub mod personnel_actions; // WP-104
pub mod roles; // WP-101
pub mod system;
pub mod workers; // WP-103 // WP-105

pub fn all() -> Router<AppState> {
    Router::new()
        .merge(system::routes())
        .merge(auth::routes())
        .merge(audit::routes())
        .merge(organization::routes())
        .merge(roles::routes())
        .merge(departments::routes())
        .merge(workers::routes())
        .merge(personnel_actions::routes())
        .merge(custom_fields::routes())
}
