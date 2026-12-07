//! Sign-in, current user, users and tokens.
use axum::Router;
use axum::extract::State;
use axum::routing::{get, post};
use hrms_core::accounts;
use hrms_core::auth::ActorType;
use hrms_store::users::{self, NewUser, User};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::AppState;
use crate::client_info::ClientInfo;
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

/// `POST /auth/login`. The client IP feeds the failed-sign-in rate limit.
async fn login(
    State(s): State<AppState>,
    client: ClientInfo,
    Json(i): Json<LoginInput>,
) -> ApiResult<axum::Json<TokenOut>> {
    Ok(axum::Json(TokenOut {
        token: users::login(&s.store, &i.email, &i.password, &client.ip).await?,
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
#[serde(deny_unknown_fields)]
struct TokenInput {
    /// Defaults to the caller.
    user_id: Option<Uuid>,
    name: String,
    actor_type: ActorType,
    /// Optional lifetime in days, 1 to 365. Absent means the token never expires.
    expires_in_days: Option<i64>,
}

async fn create_token(
    State(s): State<AppState>,
    Auth(a): Auth,
    Json(i): Json<TokenInput>,
) -> ApiResult<(axum::http::StatusCode, axum::Json<TokenOut>)> {
    let expires_at = accounts::token_expiry(i.expires_in_days, hrms_store::db::now())?;
    let token = users::create_token_expiring(
        &s.store,
        &a,
        i.user_id.unwrap_or(a.user_id),
        &i.name,
        i.actor_type,
        expires_at,
    )
    .await?;
    Ok((
        axum::http::StatusCode::CREATED,
        axum::Json(TokenOut { token }),
    ))
}

#[cfg(test)]
mod tests {
    use crate::testing::TestApp;
    use serde_json::json;

    /// An owner's agent token, created through the API.
    async fn owner_agent_token(app: &TestApp) -> String {
        let (s, t) = app
            .post(
                "/api/v1/tokens",
                json!({ "name": "claude", "actor_type": "agent" }),
            )
            .await;
        assert_eq!(s, 201, "{t}");
        t["token"].as_str().unwrap().to_string()
    }

    #[tokio::test]
    async fn agent_token_cannot_create_tokens_or_users() {
        let app = TestApp::new().await;
        let agent = owner_agent_token(&app).await;

        let (s, body) = app
            .post_as(
                "/api/v1/tokens",
                &agent,
                json!({ "name": "escape", "actor_type": "user" }),
            )
            .await;
        assert_eq!(s, 403, "{body}");

        let (s, body) = app
            .post_as(
                "/api/v1/users",
                &agent,
                json!({ "email": "new@test.dev", "display_name": "New", "roles": ["owner"] }),
            )
            .await;
        assert_eq!(s, 403, "{body}");
    }

    #[tokio::test]
    async fn agent_owner_cannot_read_sensitive_data() {
        let app = TestApp::new().await;
        let (s, employer) = app
            .post(
                "/api/v1/legal-employers",
                json!({
                    "name": "Studio LLC", "ein": "12-3456789",
                    "address": { "line1": "1 Main St", "city": "Orlando", "state": "FL", "postal_code": "32801" }
                }),
            )
            .await;
        assert_eq!(s, 201, "{employer}");
        let (s, worker) = app
            .post(
                "/api/v1/workers",
                json!({
                    "legal_first_name": "Ada", "legal_last_name": "Lovelace",
                    "email": "ada@example.com", "worker_type": "employee",
                    "legal_employer_id": employer["id"], "flsa_status": "non_exempt"
                }),
            )
            .await;
        assert_eq!(s, 201, "{worker}");
        let path = format!(
            "/api/v1/workers/{}/sensitive",
            worker["id"].as_str().unwrap()
        );

        let (s, _) = app.get(&path).await;
        assert_eq!(s, 200);

        let agent = owner_agent_token(&app).await;
        let (s, body) = app.get_as(&path, &agent).await;
        assert_eq!(s, 403, "{body}");
    }

    #[tokio::test]
    async fn token_name_must_be_1_to_100_characters() {
        let app = TestApp::new().await;
        let (s, body) = app
            .post(
                "/api/v1/tokens",
                json!({ "name": "", "actor_type": "agent" }),
            )
            .await;
        assert_eq!(s, 422, "{body}");
        assert_eq!(body["error"]["fields"][0]["field"], "name");
        let long = "x".repeat(101);
        let (s, body) = app
            .post(
                "/api/v1/tokens",
                json!({ "name": long, "actor_type": "agent" }),
            )
            .await;
        assert_eq!(s, 422, "{body}");
        assert_eq!(body["error"]["fields"][0]["field"], "name");
    }
}
