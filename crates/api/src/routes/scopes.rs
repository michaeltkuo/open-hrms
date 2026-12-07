//! Scoped permissions for managers (PLT-2): grants of extra workers to a user.
//! `GET /users/{id}/scopes`, `POST /users/{id}/scopes`, `DELETE /user-scopes/{id}`.
use axum::Router;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{delete, get};
use hrms_core::scopes::{NewUserScope, UserScope};
use hrms_store::scopes as store;
use uuid::Uuid;

use crate::AppState;
use crate::error::ApiResult;
use crate::extract::{Auth, Json, Path};

type Out<T> = ApiResult<axum::Json<T>>;
type Created<T> = ApiResult<(StatusCode, axum::Json<T>)>;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/users/{id}/scopes", get(list_scopes).post(add_scope))
        .route("/user-scopes/{id}", delete(remove_scope))
}

async fn list_scopes(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<Vec<UserScope>> {
    Ok(axum::Json(store::list_user_scopes(&s.store, &a, id).await?))
}

async fn add_scope(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    Json(i): Json<NewUserScope>,
) -> Created<UserScope> {
    Ok((
        StatusCode::CREATED,
        axum::Json(store::add_user_scope(&s.store, &a, id, i).await?),
    ))
}

async fn remove_scope(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    store::remove_user_scope(&s.store, &a, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use crate::testing::TestApp;
    use axum::http::Method;
    use serde_json::json;

    async fn employer(app: &TestApp) -> String {
        let (status, body) = app
            .post(
                "/api/v1/legal-employers",
                json!({
                    "name": "Studio LLC",
                    "address": { "line1": "1 Main St", "city": "Orlando", "state": "FL", "postal_code": "32801" }
                }),
            )
            .await;
        assert_eq!(status, 201, "{body}");
        body["id"].as_str().unwrap().to_string()
    }

    #[tokio::test]
    async fn grant_list_and_revoke_a_scope_over_http() {
        let app = TestApp::new().await;
        let employer_id = employer(&app).await;
        let (status, user) = app
            .post(
                "/api/v1/users",
                json!({ "email": "lead@test.dev", "display_name": "Lead", "roles": ["manager"] }),
            )
            .await;
        assert_eq!(status, 201, "{user}");
        let user_id = user["id"].as_str().unwrap().to_string();

        let path = format!("/api/v1/users/{user_id}/scopes");
        let (status, body) = app
            .post(
                &path,
                json!({ "kind": "legal_employer", "ref_id": employer_id }),
            )
            .await;
        assert_eq!(status, 201, "{body}");
        let scope_id = body["id"].as_str().unwrap().to_string();
        assert_eq!(body["kind"], "legal_employer");

        let (status, body) = app.get(&path).await;
        assert_eq!(status, 200);
        assert_eq!(body.as_array().unwrap().len(), 1);

        let (status, body) = app
            .post(
                &path,
                json!({ "kind": "legal_employer", "ref_id": employer_id }),
            )
            .await;
        assert_eq!(status, 409, "{body}");

        let (status, body) = app
            .post(
                &path,
                json!({ "kind": "department", "ref_id": uuid::Uuid::now_v7() }),
            )
            .await;
        assert_eq!(status, 422, "{body}");
        assert_eq!(body["error"]["fields"][0]["field"], "ref_id");

        let (status, _) = app
            .request(
                Method::DELETE,
                &format!("/api/v1/user-scopes/{scope_id}"),
                &app.token,
                None,
            )
            .await;
        assert_eq!(status, 204);
        let (_, body) = app.get(&path).await;
        assert!(body.as_array().unwrap().is_empty());
    }

    #[tokio::test]
    async fn scope_routes_need_users_manage() {
        let app = TestApp::new().await;
        let manager = app.token_for(&["manager"]).await;
        let (status, _) = app
            .request(
                Method::GET,
                &format!("/api/v1/users/{}/scopes", uuid::Uuid::now_v7()),
                &manager,
                None,
            )
            .await;
        assert_eq!(status, 403);
        let (status, _) = app
            .post_as(
                &format!("/api/v1/users/{}/scopes", uuid::Uuid::now_v7()),
                &manager,
                json!({ "kind": "department", "ref_id": uuid::Uuid::now_v7() }),
            )
            .await;
        assert_eq!(status, 403);
    }
}
