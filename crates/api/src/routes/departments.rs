//! Departments (WP-102). Same shape as the reference slice in `organization.rs`.
//! list = GET /departments (?include_inactive=true), create = POST /departments (201),
//! get = GET /departments/{id}, update = PATCH /departments/{id}.
use axum::Router;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use hrms_core::departments::*;
use hrms_store::departments as store;
use serde::Deserialize;
use uuid::Uuid;

use crate::AppState;
use crate::error::ApiResult;
use crate::extract::{Auth, Json, Path, Query};

type Out<T> = ApiResult<axum::Json<T>>;
type Created<T> = ApiResult<(StatusCode, axum::Json<T>)>;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/departments",
            get(list_departments).post(create_department),
        )
        .route(
            "/departments/{id}",
            get(get_department).patch(update_department),
        )
}

#[derive(Deserialize, Default)]
struct ListQuery {
    #[serde(default)]
    include_inactive: bool,
}

async fn list_departments(
    State(s): State<AppState>,
    Auth(a): Auth,
    Query(q): Query<ListQuery>,
) -> Out<Vec<Department>> {
    Ok(axum::Json(
        store::list_departments(&s.store, &a, q.include_inactive).await?,
    ))
}
async fn create_department(
    State(s): State<AppState>,
    Auth(a): Auth,
    Json(i): Json<NewDepartment>,
) -> Created<Department> {
    Ok((
        StatusCode::CREATED,
        axum::Json(store::create_department(&s.store, &a, i).await?),
    ))
}
async fn get_department(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<Department> {
    Ok(axum::Json(store::get_department(&s.store, &a, id).await?))
}
async fn update_department(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    Json(i): Json<UpdateDepartment>,
) -> Out<Department> {
    Ok(axum::Json(
        store::update_department(&s.store, &a, id, i).await?,
    ))
}

#[cfg(test)]
mod tests {
    use crate::testing::TestApp;
    use serde_json::json;

    #[tokio::test]
    async fn department_hierarchy_over_http() {
        let app = TestApp::new().await;
        let (status, root) = app
            .post(
                "/api/v1/departments",
                json!({ "name": "Operations", "code": "OPS" }),
            )
            .await;
        assert_eq!(status, 201, "{root}");
        let root_id = root["id"].clone();

        let (status, child) = app
            .post(
                "/api/v1/departments",
                json!({ "name": "Field", "parent_id": root_id }),
            )
            .await;
        assert_eq!(status, 201, "{child}");
        let child_id = child["id"].clone();

        // Same name under the same parent, different case: 409.
        let (status, body) = app
            .post(
                "/api/v1/departments",
                json!({ "name": "FIELD", "parent_id": root_id }),
            )
            .await;
        assert_eq!(status, 409, "{body}");
        assert_eq!(body["error"]["code"], "conflict");

        // Duplicate code: 409.
        let (status, body) = app
            .post(
                "/api/v1/departments",
                json!({ "name": "Other", "code": "OPS" }),
            )
            .await;
        assert_eq!(status, 409, "{body}");

        // Unknown parent: 422 on parent_id.
        let (status, body) = app
            .post(
                "/api/v1/departments",
                json!({ "name": "Lost", "parent_id": "0190c0de-0000-7000-8000-000000000000" }),
            )
            .await;
        assert_eq!(status, 422, "{body}");
        assert_eq!(body["error"]["code"], "validation");
        assert_eq!(body["error"]["fields"][0]["field"], "parent_id");

        // Bad name and code: 422, every field listed.
        let (status, body) = app
            .post("/api/v1/departments", json!({ "name": "", "code": "a b" }))
            .await;
        assert_eq!(status, 422, "{body}");
        let fields: Vec<_> = body["error"]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["field"].as_str().unwrap())
            .collect();
        assert_eq!(fields, ["name", "code"]);

        // Cycle: the root cannot move under its child.
        let (status, body) = app
            .patch(
                &format!("/api/v1/departments/{}", root["id"].as_str().unwrap()),
                json!({ "parent_id": child_id }),
            )
            .await;
        assert_eq!(status, 422, "{body}");
        assert_eq!(
            body["error"]["fields"][0]["message"],
            "would create a cycle"
        );

        // Deactivating a parent with an active child: 422 on active.
        let (status, body) = app
            .patch(
                &format!("/api/v1/departments/{}", root["id"].as_str().unwrap()),
                json!({ "active": false }),
            )
            .await;
        assert_eq!(status, 422, "{body}");
        assert_eq!(body["error"]["fields"][0]["field"], "active");
        assert_eq!(
            body["error"]["fields"][0]["message"],
            "has active sub-departments"
        );

        // Default list hides inactive departments; include_inactive shows them.
        let (status, body) = app
            .patch(
                &format!("/api/v1/departments/{}", child["id"].as_str().unwrap()),
                json!({ "active": false }),
            )
            .await;
        assert_eq!(status, 200, "{body}");
        let (status, body) = app.get("/api/v1/departments").await;
        assert_eq!(status, 200);
        assert_eq!(body.as_array().unwrap().len(), 1);
        let (status, body) = app.get("/api/v1/departments?include_inactive=true").await;
        assert_eq!(status, 200);
        assert_eq!(body.as_array().unwrap().len(), 2);

        let (status, body) = app
            .get(&format!(
                "/api/v1/departments/{}",
                root["id"].as_str().unwrap()
            ))
            .await;
        assert_eq!(status, 200);
        assert_eq!(body["name"], "Operations");

        let (status, body) = app
            .get("/api/v1/departments/0190c0de-0000-7000-8000-000000000001")
            .await;
        assert_eq!(status, 404, "{body}");
        assert_eq!(body["error"]["code"], "not_found");
    }

    #[tokio::test]
    async fn null_clears_and_inactive_parent_is_422() {
        let app = TestApp::new().await;
        let (status, root) = app
            .post(
                "/api/v1/departments",
                json!({ "name": "Ops", "code": "OPS" }),
            )
            .await;
        assert_eq!(status, 201, "{root}");
        let root_path = format!("/api/v1/departments/{}", root["id"].as_str().unwrap());
        let (status, child) = app
            .post(
                "/api/v1/departments",
                json!({ "name": "Field", "code": "FLD", "parent_id": root["id"] }),
            )
            .await;
        assert_eq!(status, 201, "{child}");
        let child_path = format!("/api/v1/departments/{}", child["id"].as_str().unwrap());

        // null clears the code and the parent.
        let (status, body) = app
            .patch(&child_path, json!({ "code": null, "parent_id": null }))
            .await;
        assert_eq!(status, 200, "{body}");
        assert!(body["code"].is_null());
        assert!(body["parent_id"].is_null());

        // Put the child back under the root, then deactivate the child first.
        let (status, body) = app
            .patch(&child_path, json!({ "parent_id": root["id"] }))
            .await;
        assert_eq!(status, 200, "{body}");
        let (status, body) = app.patch(&child_path, json!({ "active": false })).await;
        assert_eq!(status, 200, "{body}");
        let (status, body) = app.patch(&root_path, json!({ "active": false })).await;
        assert_eq!(status, 200, "{body}");

        // An active department under the inactive parent: 422 on parent_id.
        let (status, body) = app.patch(&child_path, json!({ "active": true })).await;
        assert_eq!(status, 422, "{body}");
        assert_eq!(body["error"]["fields"][0]["field"], "parent_id");
        assert_eq!(body["error"]["fields"][0]["message"], "parent is inactive");
    }

    #[tokio::test]
    async fn managers_get_403_on_write() {
        let app = TestApp::new().await;
        let token = app.token_for(&["manager"]).await;
        let (status, body) = app
            .post_as("/api/v1/departments", &token, json!({ "name": "Nope" }))
            .await;
        assert_eq!(status, 403, "{body}");
        assert_eq!(body["error"]["code"], "forbidden");
    }

    #[tokio::test]
    async fn department_code_is_unique_ignoring_case() {
        let app = TestApp::new().await;
        let (status, body) = app
            .post(
                "/api/v1/departments",
                json!({ "name": "Ops", "code": "ab" }),
            )
            .await;
        assert_eq!(status, 201, "{body}");
        let (status, body) = app
            .post(
                "/api/v1/departments",
                json!({ "name": "Sales", "code": "AB" }),
            )
            .await;
        assert_eq!(status, 409, "{body}");
        assert_eq!(body["error"]["message"], "code already in use");
    }
}
