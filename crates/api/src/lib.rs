//! HTTP API under `/api/v1`. Handlers are thin: extract `Auth`, call one
//! `hrms_store` function, return JSON. All rules live in `hrms_store` / `hrms_core`.
pub mod client_info;
pub mod error;
pub mod extract;
pub mod pending_registry;
pub mod routes;

use axum::Router;
use hrms_store::Store;

#[derive(Clone)]
pub struct AppState {
    pub store: Store,
}

/// The full API router, mounted at `/api/v1`.
pub fn router(state: AppState) -> Router {
    Router::new()
        .nest("/api/v1", routes::all())
        .with_state(state)
}

#[cfg(test)]
pub mod testing;
