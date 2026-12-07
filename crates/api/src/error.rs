use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use hrms_core::Error;
use serde_json::json;

/// Wraps `hrms_core::Error` so handlers can use `?`.
///
/// Error body shape (every error):
/// `{ "error": { "code": "validation", "message": "...", "fields": [{ "field": "...", "message": "..." }] } }`
pub struct ApiError(pub Error);

impl From<Error> for ApiError {
    fn from(e: Error) -> Self {
        ApiError(e)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, code) = match &self.0 {
            Error::Validation(_) => (StatusCode::UNPROCESSABLE_ENTITY, "validation"),
            Error::NotFound(_) => (StatusCode::NOT_FOUND, "not_found"),
            Error::Conflict(_) => (StatusCode::CONFLICT, "conflict"),
            Error::Unauthorized => (StatusCode::UNAUTHORIZED, "unauthorized"),
            Error::Forbidden(_) => (StatusCode::FORBIDDEN, "forbidden"),
            Error::TooManyRequests(_) => (StatusCode::TOO_MANY_REQUESTS, "rate_limited"),
            Error::Internal(m) => {
                tracing::error!("internal error: {m}");
                (StatusCode::INTERNAL_SERVER_ERROR, "internal")
            }
        };
        let fields = match &self.0 {
            Error::Validation(f) => serde_json::to_value(f).unwrap_or_default(),
            _ => json!([]),
        };
        let message = match &self.0 {
            Error::Internal(_) => "internal error".to_string(),
            // The bare text: "name already in use", not "conflict: name already in use".
            Error::Conflict(m) => m.clone(),
            e => e.to_string(),
        };
        (
            status,
            Json(json!({ "error": { "code": code, "message": message, "fields": fields } })),
        )
            .into_response()
    }
}

pub type ApiResult<T> = Result<T, ApiError>;
