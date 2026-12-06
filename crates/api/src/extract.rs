use axum::extract::{FromRequestParts, Json as AxumJson};
use axum::http::request::Parts;
use axum::response::{IntoResponse, Response};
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

/// Path-parameter extractor. A rejection (e.g. a malformed UUID) uses the standard 422 shape with
/// field `_path`.
pub struct Path<T>(pub T);

impl<T, S> FromRequestParts<S> for Path<T>
where
    T: serde::de::DeserializeOwned + Send,
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        match axum::extract::Path::<T>::from_request_parts(parts, state).await {
            Ok(axum::extract::Path(v)) => Ok(Path(v)),
            Err(e) => Err(ApiError(Error::Validation(vec![FieldError::new(
                "_path",
                e.body_text(),
            )]))),
        }
    }
}

/// Query-string extractor. A rejection (e.g. `status=retired`) uses the standard 422 shape with
/// field `_query`.
pub struct Query<T>(pub T);

impl<T, S> FromRequestParts<S> for Query<T>
where
    T: serde::de::DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        match axum::extract::Query::<T>::from_request_parts(parts, state).await {
            Ok(axum::extract::Query(v)) => Ok(Query(v)),
            Err(e) => Err(ApiError(Error::Validation(vec![FieldError::new(
                "_query",
                e.body_text(),
            )]))),
        }
    }
}

/// The `limit` and `offset` query parameters of a paged list. Extract it next to the route's own
/// filter query; each extractor ignores the other's parameters.
#[derive(Debug, Default, serde::Deserialize)]
pub struct PageQuery {
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

impl PageQuery {
    /// Validates the values: 422 on `limit` outside 1..=1000 or a negative `offset`. Nothing is clamped.
    pub fn page(&self, default_limit: i64) -> Result<hrms_store::db::Page, ApiError> {
        Ok(hrms_store::db::Page::from_query(
            self.limit,
            self.offset,
            default_limit,
        )?)
    }
}

/// A JSON array body with the `X-Total-Count` header (the total before paging).
pub fn paged_json<T: serde::Serialize>(items: Vec<T>, total: i64) -> Response {
    let mut resp = AxumJson(items).into_response();
    resp.headers_mut()
        .insert("x-total-count", axum::http::HeaderValue::from(total));
    resp
}
