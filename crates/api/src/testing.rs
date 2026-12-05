//! In-process HTTP test client. `TestApp::new()` gives a fresh database with an owner token.
use axum::body::Body;
use axum::http::{Method, Request};
use http_body_util::BodyExt;
use serde_json::Value;
use tower::ServiceExt;

use crate::{AppState, router};

pub struct TestApp {
    pub state: AppState,
    pub token: String,
}

impl TestApp {
    pub async fn new() -> Self {
        let store = hrms_store::Store::memory().await.unwrap();
        let b = hrms_store::users::init_organization(
            &store,
            "Test Org",
            hrms_store::users::NewUser {
                email: "owner@test.dev".into(),
                display_name: "Owner".into(),
                password: None,
                roles: vec![],
                worker_id: None,
            },
        )
        .await
        .unwrap();
        TestApp {
            state: AppState { store },
            token: b.token,
        }
    }

    pub async fn request(
        &self,
        method: Method,
        path: &str,
        token: &str,
        body: Option<Value>,
    ) -> (u16, Value) {
        let mut req = Request::builder()
            .method(method)
            .uri(path)
            .header("authorization", format!("Bearer {token}"));
        let body = match body {
            Some(b) => {
                req = req.header("content-type", "application/json");
                Body::from(b.to_string())
            }
            None => Body::empty(),
        };
        let resp = router(self.state.clone())
            .oneshot(req.body(body).unwrap())
            .await
            .unwrap();
        let status = resp.status().as_u16();
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        let json = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes)
                .unwrap_or(Value::String(String::from_utf8_lossy(&bytes).into()))
        };
        (status, json)
    }

    pub async fn get(&self, path: &str) -> (u16, Value) {
        self.request(Method::GET, path, &self.token, None).await
    }
    pub async fn get_as(&self, path: &str, token: &str) -> (u16, Value) {
        self.request(Method::GET, path, token, None).await
    }
    pub async fn post(&self, path: &str, body: Value) -> (u16, Value) {
        self.request(Method::POST, path, &self.token, Some(body))
            .await
    }
    pub async fn post_as(&self, path: &str, token: &str, body: Value) -> (u16, Value) {
        self.request(Method::POST, path, token, Some(body)).await
    }
    pub async fn patch(&self, path: &str, body: Value) -> (u16, Value) {
        self.request(Method::PATCH, path, &self.token, Some(body))
            .await
    }

    /// Creates a user with the given access roles and returns their token.
    pub async fn token_for(&self, roles: &[&str]) -> String {
        let email = format!("{}@test.dev", hrms_core::ids::new_id());
        let (s, u) = self
            .post(
                "/api/v1/users",
                serde_json::json!({ "email": email, "display_name": "U", "roles": roles }),
            )
            .await;
        assert_eq!(s, 201, "{u}");
        let (s, t) = self
            .post(
                "/api/v1/tokens",
                serde_json::json!({ "user_id": u["id"], "name": "t", "actor_type": "user" }),
            )
            .await;
        assert_eq!(s, 201, "{t}");
        t["token"].as_str().unwrap().to_string()
    }
}
