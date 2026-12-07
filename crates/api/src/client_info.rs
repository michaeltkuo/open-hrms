//! Who is on the other end of a request, for e-signature records and login rate limiting (v0.2 scaffold).
use std::net::SocketAddr;

use axum::extract::{ConnectInfo, FromRequestParts};
use axum::http::request::Parts;

use crate::error::ApiError;

/// Client IP and user agent. IP: first `X-Forwarded-For` entry, else the socket address
/// (when the server was started with connect info), else `"unknown"`. Never rejects.
#[derive(Debug, Clone)]
pub struct ClientInfo {
    pub ip: String,
    pub user_agent: String,
}

impl<S: Send + Sync> FromRequestParts<S> for ClientInfo {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        let header = |name: &str| {
            parts
                .headers
                .get(name)
                .and_then(|h| h.to_str().ok())
                .map(|s| s.trim().to_string())
        };
        let forwarded = header("x-forwarded-for")
            .and_then(|v| v.split(',').next().map(|s| s.trim().to_string()))
            .filter(|s| !s.is_empty());
        let socket = parts
            .extensions
            .get::<ConnectInfo<SocketAddr>>()
            .map(|c| c.0.ip().to_string());
        Ok(ClientInfo {
            ip: forwarded.or(socket).unwrap_or_else(|| "unknown".into()),
            user_agent: header("user-agent")
                .map(|s| s.chars().take(500).collect())
                .unwrap_or_default(),
        })
    }
}
