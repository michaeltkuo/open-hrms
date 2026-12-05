//! Sign-in, current user, users and tokens.
use axum::Router;
use axum::extract::State;
use axum::routing::{get, post};
use hrms_core::auth::ActorType;
use hrms_store::users::{self, NewUser, User};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::AppState;
use crate::error::ApiResult;
use crate::extract::{Auth, Json};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/auth/login", post(login))
        .route("/me", get(me))
        .route("/users", get(list_users).post(create_user))
        .route("/tokens", post(create_token))
}

#[derive(Deserialize)]
struct LoginInput {
    email: String,
    password: String,
}

#[derive(Serialize)]
struct TokenOut {
    token: String,
}

async fn login(
    State(s): State<AppState>,
    Json(i): Json<LoginInput>,
) -> ApiResult<axum::Json<TokenOut>> {
    Ok(axum::Json(TokenOut {
        token: users::login(&s.store, &i.email, &i.password).await?,
    }))
}

async fn me(State(s): State<AppState>, Auth(a): Auth) -> ApiResult<axum::Json<User>> {
    Ok(axum::Json(
        users::get_user(&s.store, a.organization_id, a.user_id).await?,
    ))
}

async fn list_users(State(s): State<AppState>, Auth(a): Auth) -> ApiResult<axum::Json<Vec<User>>> {
    Ok(axum::Json(users::list_users(&s.store, &a).await?))
}

async fn create_user(
    State(s): State<AppState>,
    Auth(a): Auth,
    Json(i): Json<NewUser>,
) -> ApiResult<(axum::http::StatusCode, axum::Json<User>)> {
    Ok((
        axum::http::StatusCode::CREATED,
        axum::Json(users::create_user(&s.store, &a, i).await?),
    ))
}

#[derive(Deserialize)]
struct TokenInput {
    /// Defaults to the caller.
    user_id: Option<Uuid>,
    name: String,
    actor_type: ActorType,
}

async fn create_token(
    State(s): State<AppState>,
    Auth(a): Auth,
    Json(i): Json<TokenInput>,
) -> ApiResult<(axum::http::StatusCode, axum::Json<TokenOut>)> {
    let token = users::create_token(
        &s.store,
        &a,
        i.user_id.unwrap_or(a.user_id),
        &i.name,
        i.actor_type,
    )
    .await?;
    Ok((
        axum::http::StatusCode::CREATED,
        axum::Json(TokenOut { token }),
    ))
}
