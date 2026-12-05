use axum::extract::{FromRequestParts, Json as AxumJson};
use axum::http::request::Parts;
use hrms_core::auth::Actor;
use hrms_core::{Error, FieldError};

use crate::AppState;
use crate::error::ApiError;

/// The authenticated caller. Reads `Authorization: Bearer <token>`.
pub struct Auth(pub Actor);

impl FromRequestParts<AppState> for Auth {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let header = parts
            .headers
            .get(axum::http::header::AUTHORIZATION)
            .and_then(|h| h.to_str().ok())
            .ok_or(Error::Unauthorized)?;
        let token = header.strip_prefix("Bearer ").ok_or(Error::Unauthorized)?;
        Ok(Auth(
            hrms_store::users::authenticate(&state.store, token.trim()).await?,
        ))
    }
}

/// JSON body extractor whose parse errors use our error shape (422 + field message).
pub struct Json<T>(pub T);

impl<T, S> axum::extract::FromRequest<S> for Json<T>
where
    T: serde::de::DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request(req: axum::extract::Request, state: &S) -> Result<Self, Self::Rejection> {
        match AxumJson::<T>::from_request(req, state).await {
            Ok(AxumJson(v)) => Ok(Json(v)),
            Err(e) => Err(ApiError(Error::Validation(vec![FieldError::new(
                "_body",
                e.body_text(),
            )]))),
        }
    }
}
