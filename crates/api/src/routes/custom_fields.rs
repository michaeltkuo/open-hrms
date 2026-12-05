//! Custom field definitions (WP-105). Thin handlers over `hrms_store::custom_fields`.
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::get;
use hrms_core::custom_fields::*;
use hrms_core::{Error, FieldError};
use hrms_store::custom_fields as store;
use serde::Deserialize;
use uuid::Uuid;

use crate::AppState;
use crate::error::{ApiError, ApiResult};
use crate::extract::{Auth, Json};

type Out<T> = ApiResult<axum::Json<T>>;
type Created<T> = ApiResult<(StatusCode, axum::Json<T>)>;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/custom-fields", get(list_fields).post(create_field))
        .route("/custom-fields/{id}", get(get_field).patch(update_field))
}

/// Query string for the list route. Parsed by hand so bad values get the standard 422 shape.
#[derive(Deserialize)]
struct ListQuery {
    entity: Option<String>,
    include_inactive: Option<String>,
}

fn invalid(field: &str, message: &str) -> ApiError {
    ApiError(Error::Validation(vec![FieldError::new(field, message)]))
}

async fn list_fields(
    State(s): State<AppState>,
    Auth(a): Auth,
    Query(q): Query<ListQuery>,
) -> Out<Vec<CustomFieldDef>> {
    let entity = match q.entity.as_deref().filter(|e| !e.is_empty()) {
        None => None,
        Some(e) => Some(
            CustomEntity::parse(e)
                .ok_or_else(|| invalid("entity", "must be worker, event, shift or agreement"))?,
        ),
    };
    let include_inactive = match q.include_inactive.as_deref() {
        None | Some("") | Some("false") => false,
        Some("true") => true,
        Some(_) => return Err(invalid("include_inactive", "must be true or false")),
    };
    Ok(axum::Json(
        store::list_custom_fields(&s.store, &a, entity, include_inactive).await?,
    ))
}

async fn create_field(
    State(s): State<AppState>,
    Auth(a): Auth,
    Json(i): Json<NewCustomFieldDef>,
) -> Created<CustomFieldDef> {
    Ok((
        StatusCode::CREATED,
        axum::Json(store::create_custom_field(&s.store, &a, i).await?),
    ))
}

async fn get_field(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<CustomFieldDef> {
    Ok(axum::Json(store::get_custom_field(&s.store, &a, id).await?))
}

async fn update_field(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    Json(body): Json<serde_json::Value>,
) -> Out<CustomFieldDef> {
    // `key` and `field_type` are fixed at create; sending them is an error, not a no-op.
    for fixed in ["key", "field_type"] {
        if body.get(fixed).is_some() {
            return Err(invalid(fixed, "cannot be changed after create"));
        }
    }
    let input: UpdateCustomFieldDef =
        serde_json::from_value(body).map_err(|e| invalid("_body", &e.to_string()))?;
    Ok(axum::Json(
        store::update_custom_field(&s.store, &a, id, input).await?,
    ))
}

#[cfg(test)]
mod tests {
    use crate::testing::TestApp;
    use serde_json::json;

    fn shirt_size() -> serde_json::Value {
        json!({
            "entity": "worker", "key": "shirt_size", "label": "Shirt size",
            "field_type": "select", "options": ["S", "M", "L"]
        })
    }

    #[tokio::test]
    async fn create_get_patch_list_over_http() {
        let app = TestApp::new().await;
        let (status, body) = app.post("/api/v1/custom-fields", shirt_size()).await;
        assert_eq!(status, 201, "{body}");
        assert_eq!(body["position"], 1);
        let id = body["id"].as_str().unwrap().to_string();

        let (status, body) = app.post("/api/v1/custom-fields", shirt_size()).await;
        assert_eq!(status, 409, "{body}");
        assert_eq!(body["error"]["code"], "conflict");

        let (status, body) = app
            .patch(
                &format!("/api/v1/custom-fields/{id}"),
                json!({ "label": "Shirt", "options": ["S", "M", "L", "XL"] }),
            )
            .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["label"], "Shirt");

        let (status, body) = app.get(&format!("/api/v1/custom-fields/{id}")).await;
        assert_eq!(status, 200);
        assert_eq!(body["options"].as_array().unwrap().len(), 4);

        let (status, body) = app.get("/api/v1/custom-fields?entity=worker").await;
        assert_eq!(status, 200);
        assert_eq!(body.as_array().unwrap().len(), 1);
        let (_, body) = app.get("/api/v1/custom-fields?entity=event").await;
        assert!(body.as_array().unwrap().is_empty());
    }

    #[tokio::test]
    async fn removing_a_select_option_is_409() {
        let app = TestApp::new().await;
        let (_, body) = app.post("/api/v1/custom-fields", shirt_size()).await;
        let id = body["id"].as_str().unwrap().to_string();
        let (status, body) = app
            .patch(
                &format!("/api/v1/custom-fields/{id}"),
                json!({ "options": ["S", "M"] }),
            )
            .await;
        assert_eq!(status, 409, "{body}");
        assert_eq!(body["error"]["code"], "conflict");
    }

    #[tokio::test]
    async fn key_and_field_type_cannot_change() {
        let app = TestApp::new().await;
        let (_, body) = app.post("/api/v1/custom-fields", shirt_size()).await;
        let path = format!("/api/v1/custom-fields/{}", body["id"].as_str().unwrap());

        let (status, body) = app.patch(&path, json!({ "key": "other" })).await;
        assert_eq!(status, 422, "{body}");
        assert_eq!(body["error"]["fields"][0]["field"], "key");

        let (status, body) = app.patch(&path, json!({ "field_type": "text" })).await;
        assert_eq!(status, 422, "{body}");
        assert_eq!(body["error"]["fields"][0]["field"], "field_type");
    }

    #[tokio::test]
    async fn invalid_input_is_422_with_field_names() {
        let app = TestApp::new().await;
        let (status, body) = app
            .post(
                "/api/v1/custom-fields",
                json!({ "entity": "worker", "key": "Bad Key", "label": "x", "field_type": "text" }),
            )
            .await;
        assert_eq!(status, 422, "{body}");
        assert_eq!(body["error"]["code"], "validation");
        assert_eq!(body["error"]["fields"][0]["field"], "key");

        let (status, body) = app
            .post(
                "/api/v1/custom-fields",
                json!({ "entity": "payroll", "key": "x", "label": "x", "field_type": "text" }),
            )
            .await;
        assert_eq!(status, 422, "{body}");

        let (status, body) = app
            .post(
                "/api/v1/custom-fields",
                json!({ "entity": "worker", "key": "color", "label": "Color", "field_type": "select" }),
            )
            .await;
        assert_eq!(status, 422, "{body}");
        assert_eq!(body["error"]["fields"][0]["field"], "options");

        let (status, body) = app
            .get("/api/v1/custom-fields?include_inactive=maybe")
            .await;
        assert_eq!(status, 422, "{body}");
        assert_eq!(body["error"]["fields"][0]["field"], "include_inactive");

        let (status, body) = app.get("/api/v1/custom-fields/not-a-uuid").await;
        assert_ne!(status, 200, "{body}");
    }

    #[tokio::test]
    async fn missing_field_is_404() {
        let app = TestApp::new().await;
        let id = hrms_core::ids::new_id();
        let (status, body) = app.get(&format!("/api/v1/custom-fields/{id}")).await;
        assert_eq!(status, 404, "{body}");
        assert_eq!(body["error"]["code"], "not_found");
    }
}
