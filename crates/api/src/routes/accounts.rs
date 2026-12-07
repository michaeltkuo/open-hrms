//! WP-203: invites, password reset, sign-out. Public routes (`/public/...`, `/auth/forgot`) take no
//! bearer token; the one-time link token in the path is the credential.
use axum::Router;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header::AUTHORIZATION};
use axum::routing::{get, post};
use hrms_core::Error;
use hrms_core::accounts::{Invite, InviteView};
use hrms_store::accounts as store_accounts;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::AppState;
use crate::error::ApiResult;
use crate::extract::{Auth, Json, Path};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/workers/{id}/invite", post(invite_worker))
        .route("/users/{id}/invite", post(invite_user))
        .route("/public/invites/{token}", get(get_invite))
        .route("/public/invites/{token}/accept", post(accept_invite))
        .route("/auth/forgot", post(forgot))
        .route("/public/password-resets/{token}", post(reset_password))
        .route("/auth/logout", post(logout))
}

/// `POST /workers/{id}/invite`: creates or reuses the worker's user and emails an invite (201).
async fn invite_worker(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> ApiResult<(StatusCode, axum::Json<Invite>)> {
    Ok((
        StatusCode::CREATED,
        axum::Json(store_accounts::invite_worker(&s.store, &a, id).await?),
    ))
}

/// `POST /users/{id}/invite`: emails an invite to an existing user (201).
async fn invite_user(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> ApiResult<(StatusCode, axum::Json<Invite>)> {
    Ok((
        StatusCode::CREATED,
        axum::Json(store_accounts::invite_user(&s.store, &a, id).await?),
    ))
}

/// `GET /public/invites/{token}`: what the invitee sees before setting a password.
async fn get_invite(
    State(s): State<AppState>,
    Path(token): Path<String>,
) -> ApiResult<axum::Json<InviteView>> {
    Ok(axum::Json(
        store_accounts::get_invite(&s.store, &token).await?,
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PasswordInput {
    password: String,
}

#[derive(Serialize)]
struct TokenOut {
    token: String,
}

/// `POST /public/invites/{token}/accept`: sets the password and returns a session token.
async fn accept_invite(
    State(s): State<AppState>,
    Path(token): Path<String>,
    Json(i): Json<PasswordInput>,
) -> ApiResult<axum::Json<TokenOut>> {
    Ok(axum::Json(TokenOut {
        token: store_accounts::accept_invite(&s.store, &token, &i.password).await?,
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ForgotInput {
    email: String,
}

/// `POST /auth/forgot`: always 202, whether or not the email has an account.
async fn forgot(State(s): State<AppState>, Json(i): Json<ForgotInput>) -> ApiResult<StatusCode> {
    store_accounts::request_password_reset(&s.store, &i.email).await?;
    Ok(StatusCode::ACCEPTED)
}

/// `POST /public/password-resets/{token}`: sets a new password and returns a session token.
async fn reset_password(
    State(s): State<AppState>,
    Path(token): Path<String>,
    Json(i): Json<PasswordInput>,
) -> ApiResult<axum::Json<TokenOut>> {
    Ok(axum::Json(TokenOut {
        token: store_accounts::reset_password(&s.store, &token, &i.password).await?,
    }))
}

/// The bearer token from the `Authorization` header.
fn bearer(headers: &HeaderMap) -> Result<String, Error> {
    headers
        .get(AUTHORIZATION)
        .and_then(|h| h.to_str().ok())
        .and_then(|h| h.strip_prefix("Bearer "))
        .map(|t| t.trim().to_string())
        .ok_or(Error::Unauthorized)
}

/// `POST /auth/logout`: revokes the token used for this request (204).
async fn logout(
    State(s): State<AppState>,
    Auth(a): Auth,
    headers: HeaderMap,
) -> ApiResult<StatusCode> {
    let token = bearer(&headers)?;
    store_accounts::logout(&s.store, &a, &token).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use crate::testing::TestApp;
    use axum::http::Method;
    use serde_json::{Value, json};

    const PASSWORD: &str = "correct horse battery";

    /// An employer and a worker with `email`; returns the worker id.
    async fn worker(app: &TestApp, email: &str) -> String {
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
        let (s, w) = app
            .post(
                "/api/v1/workers",
                json!({
                    "legal_first_name": "Ada", "legal_last_name": "Lovelace",
                    "email": email, "worker_type": "employee",
                    "legal_employer_id": employer["id"], "flsa_status": "non_exempt"
                }),
            )
            .await;
        assert_eq!(s, 201, "{w}");
        w["id"].as_str().unwrap().to_string()
    }

    /// The plain link token in the newest email to `to`, after `marker` (`/invite/` or `/reset/`).
    async fn link_token(app: &TestApp, to: &str, marker: &str) -> String {
        let body: String = sqlx::query_scalar(
            "SELECT body FROM email_outbox WHERE to_address = ? ORDER BY created_at DESC, id DESC LIMIT 1",
        )
        .bind(to)
        .fetch_one(&app.state.store.pool)
        .await
        .unwrap();
        let start = body.find(marker).expect("link in email") + marker.len();
        body[start..start + 64].to_string()
    }

    async fn outbox_count(app: &TestApp, to: &str) -> i64 {
        sqlx::query_scalar("SELECT COUNT(*) FROM email_outbox WHERE to_address = ?")
            .bind(to)
            .fetch_one(&app.state.store.pool)
            .await
            .unwrap()
    }

    /// Invites `email` through the API and returns the accept-able link token.
    async fn invite(app: &TestApp, email: &str) -> String {
        let id = worker(app, email).await;
        let (s, body) = app
            .post(&format!("/api/v1/workers/{id}/invite"), json!({}))
            .await;
        assert_eq!(s, 201, "{body}");
        assert!(
            body.get("token").is_none(),
            "the link never comes back in the API"
        );
        link_token(app, email, "/invite/").await
    }

    async fn public_post(app: &TestApp, path: &str, body: Value) -> (u16, Value) {
        app.request(Method::POST, path, "", Some(body)).await
    }

    #[tokio::test]
    async fn invite_accept_then_login() {
        let app = TestApp::new().await;
        let token = invite(&app, "ada@test.dev").await;

        let (s, view) = app.get(&format!("/api/v1/public/invites/{token}")).await;
        assert_eq!(s, 200, "{view}");
        assert_eq!(view["email"], "ada@test.dev");
        assert_eq!(view["organization_name"], "Test Org");

        let (s, body) = public_post(
            &app,
            &format!("/api/v1/public/invites/{token}/accept"),
            json!({ "password": PASSWORD }),
        )
        .await;
        assert_eq!(s, 200, "{body}");
        let session = body["token"].as_str().unwrap().to_string();
        let (s, me) = app.get_as("/api/v1/me", &session).await;
        assert_eq!(s, 200, "{me}");
        assert_eq!(me["email"], "ada@test.dev");

        let (s, body) = public_post(
            &app,
            "/api/v1/auth/login",
            json!({ "email": "ada@test.dev", "password": PASSWORD }),
        )
        .await;
        assert_eq!(s, 200, "{body}");
    }

    #[tokio::test]
    async fn reused_invite_is_404() {
        let app = TestApp::new().await;
        let token = invite(&app, "ada@test.dev").await;
        let accept = format!("/api/v1/public/invites/{token}/accept");
        assert_eq!(
            public_post(&app, &accept, json!({ "password": PASSWORD }))
                .await
                .0,
            200
        );
        let (s, _) = app.get(&format!("/api/v1/public/invites/{token}")).await;
        assert_eq!(s, 404);
        let (s, _) = public_post(&app, &accept, json!({ "password": PASSWORD })).await;
        assert_eq!(s, 404);
    }

    #[tokio::test]
    async fn agent_cannot_invite() {
        let app = TestApp::new().await;
        let id = worker(&app, "ada@test.dev").await;
        let (s, t) = app
            .post(
                "/api/v1/tokens",
                json!({ "name": "claude", "actor_type": "agent" }),
            )
            .await;
        assert_eq!(s, 201, "{t}");
        let agent = t["token"].as_str().unwrap().to_string();
        let (s, body) = app
            .post_as(&format!("/api/v1/workers/{id}/invite"), &agent, json!({}))
            .await;
        assert_eq!(s, 403, "{body}");
        let (s, body) = app
            .post_as(&format!("/api/v1/users/{id}/invite"), &agent, json!({}))
            .await;
        assert_eq!(s, 403, "{body}");
    }

    #[tokio::test]
    async fn short_password_is_422() {
        let app = TestApp::new().await;
        let token = invite(&app, "ada@test.dev").await;
        let (s, body) = public_post(
            &app,
            &format!("/api/v1/public/invites/{token}/accept"),
            json!({ "password": "short" }),
        )
        .await;
        assert_eq!(s, 422, "{body}");
        assert_eq!(body["error"]["fields"][0]["field"], "password");
    }

    #[tokio::test]
    async fn forgot_is_202_for_unknown_email_and_sends_nothing() {
        let app = TestApp::new().await;
        let (s, _) = public_post(
            &app,
            "/api/v1/auth/forgot",
            json!({ "email": "nobody@test.dev" }),
        )
        .await;
        assert_eq!(s, 202);
        assert_eq!(outbox_count(&app, "nobody@test.dev").await, 0);
    }

    #[tokio::test]
    async fn reset_flow_revokes_old_sessions() {
        let app = TestApp::new().await;
        let token = invite(&app, "ada@test.dev").await;
        let (_, body) = public_post(
            &app,
            &format!("/api/v1/public/invites/{token}/accept"),
            json!({ "password": PASSWORD }),
        )
        .await;
        let old = body["token"].as_str().unwrap().to_string();

        let (s, _) = public_post(
            &app,
            "/api/v1/auth/forgot",
            json!({ "email": "ada@test.dev" }),
        )
        .await;
        assert_eq!(s, 202);
        let reset = link_token(&app, "ada@test.dev", "/reset/").await;
        let (s, body) = public_post(
            &app,
            &format!("/api/v1/public/password-resets/{reset}"),
            json!({ "password": "a brand new password" }),
        )
        .await;
        assert_eq!(s, 200, "{body}");
        let new = body["token"].as_str().unwrap().to_string();

        assert_eq!(app.get_as("/api/v1/me", &old).await.0, 401);
        assert_eq!(app.get_as("/api/v1/me", &new).await.0, 200);
    }

    #[tokio::test]
    async fn five_bad_passwords_then_429() {
        let app = TestApp::new().await;
        let token = invite(&app, "ada@test.dev").await;
        let (s, _) = public_post(
            &app,
            &format!("/api/v1/public/invites/{token}/accept"),
            json!({ "password": PASSWORD }),
        )
        .await;
        assert_eq!(s, 200);
        let login = |password: &str| {
            public_post(
                &app,
                "/api/v1/auth/login",
                json!({ "email": "ada@test.dev", "password": password }),
            )
        };
        for _ in 0..5 {
            assert_eq!(login("wrong password!").await.0, 401);
        }
        let (s, body) = login(PASSWORD).await;
        assert_eq!(s, 429, "{body}");
        assert_eq!(body["error"]["code"], "rate_limited");
    }

    #[tokio::test]
    async fn expired_session_is_401() {
        let app = TestApp::new().await;
        let (s, t) = app
            .post(
                "/api/v1/tokens",
                json!({ "name": "short", "actor_type": "user", "expires_in_days": 1 }),
            )
            .await;
        assert_eq!(s, 201, "{t}");
        let token = t["token"].as_str().unwrap().to_string();
        assert_eq!(app.get_as("/api/v1/me", &token).await.0, 200);
        sqlx::query("UPDATE api_tokens SET expires_at = ? WHERE token_hash = ?")
            .bind(chrono::Utc::now() - chrono::Duration::minutes(1))
            .bind(hrms_core::accounts::sha256_hex(&token))
            .execute(&app.state.store.pool)
            .await
            .unwrap();
        assert_eq!(app.get_as("/api/v1/me", &token).await.0, 401);
    }

    #[tokio::test]
    async fn logout_is_204_then_401() {
        let app = TestApp::new().await;
        let token = invite(&app, "ada@test.dev").await;
        let (_, body) = public_post(
            &app,
            &format!("/api/v1/public/invites/{token}/accept"),
            json!({ "password": PASSWORD }),
        )
        .await;
        let session = body["token"].as_str().unwrap().to_string();
        let (s, _) = app
            .request(Method::POST, "/api/v1/auth/logout", &session, None)
            .await;
        assert_eq!(s, 204);
        assert_eq!(app.get_as("/api/v1/me", &session).await.0, 401);
    }

    #[tokio::test]
    async fn token_expiry_must_be_1_to_365_days() {
        let app = TestApp::new().await;
        for days in [0, 366, -3] {
            let (s, body) = app
                .post(
                    "/api/v1/tokens",
                    json!({ "name": "x", "actor_type": "agent", "expires_in_days": days }),
                )
                .await;
            assert_eq!(s, 422, "{body}");
            assert_eq!(body["error"]["fields"][0]["field"], "expires_in_days");
        }
        let (s, body) = app
            .post(
                "/api/v1/tokens",
                json!({ "name": "x", "actor_type": "agent", "expires_in_days": 365 }),
            )
            .await;
        assert_eq!(s, 201, "{body}");
    }
}
