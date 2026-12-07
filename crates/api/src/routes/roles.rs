//! Job role routes (WP-101). Thin handlers over `hrms_store::roles`.
//! Paths: list = GET /job-roles, create = POST /job-roles (201), get = GET /job-roles/{id},
//! update = PATCH /job-roles/{id}.
use axum::Router;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use hrms_core::roles::*;
use hrms_core::{Error, FieldError};
use hrms_store::roles as store;
use serde::Deserialize;
use uuid::Uuid;

use crate::AppState;
use crate::error::ApiResult;
use crate::extract::{Auth, Json, Path, Query};

type Out<T> = ApiResult<axum::Json<T>>;
type Created<T> = ApiResult<(StatusCode, axum::Json<T>)>;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/job-roles", get(list_roles).post(create_role))
        .route("/job-roles/{id}", get(get_role).patch(update_role))
}

#[derive(Deserialize)]
struct ListParams {
    /// "true" or "false" (the default). Read as text so a bad value gets the standard 422 shape.
    include_inactive: Option<String>,
}

fn parse_flag(v: Option<&str>) -> Result<bool, Error> {
    match v {
        None | Some("false") => Ok(false),
        Some("true") => Ok(true),
        Some(_) => Err(Error::Validation(vec![FieldError::new(
            "include_inactive",
            "must be true or false",
        )])),
    }
}

async fn list_roles(
    State(s): State<AppState>,
    Auth(a): Auth,
    Query(q): Query<ListParams>,
) -> Out<Vec<JobRole>> {
    let include_inactive = parse_flag(q.include_inactive.as_deref())?;
    Ok(axum::Json(
        store::list_job_roles(&s.store, &a, include_inactive).await?,
    ))
}
async fn create_role(
    State(s): State<AppState>,
    Auth(a): Auth,
    Json(i): Json<NewJobRole>,
) -> Created<JobRole> {
    Ok((
        StatusCode::CREATED,
        axum::Json(store::create_job_role(&s.store, &a, i).await?),
    ))
}
async fn get_role(State(s): State<AppState>, Auth(a): Auth, Path(id): Path<Uuid>) -> Out<JobRole> {
    Ok(axum::Json(store::get_job_role(&s.store, &a, id).await?))
}
async fn update_role(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    Json(i): Json<UpdateJobRole>,
) -> Out<JobRole> {
    Ok(axum::Json(
        store::update_job_role(&s.store, &a, id, i).await?,
    ))
}

#[cfg(test)]
mod tests {
    use crate::testing::TestApp;
    use serde_json::{Value, json};

    fn sample(name: &str) -> Value {
        json!({
            "name": name,
            "description": "Assists the lead photographer",
            "default_pay_basis": "per_event",
            "default_rate": 15000,
            "eligibility": "both",
            "workers_comp_code": "8810",
            "eeo1_category": "professionals"
        })
    }

    /// Field names from a 422 response body.
    fn error_fields(body: &Value) -> Vec<String> {
        body["error"]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["field"].as_str().unwrap().to_string())
            .collect()
    }

    #[tokio::test]
    async fn create_then_get_list_and_update() {
        let app = TestApp::new().await;
        let (status, body) = app
            .post("/api/v1/job-roles", sample("Second Shooter"))
            .await;
        assert_eq!(status, 201, "{body}");
        assert_eq!(body["default_pay_basis"], "per_event");
        assert_eq!(body["default_rate"], 15000);
        assert_eq!(body["flsa_exempt_eligible"], false);
        assert_eq!(body["active"], true);
        let id = body["id"].as_str().unwrap().to_string();

        let (status, body) = app.get(&format!("/api/v1/job-roles/{id}")).await;
        assert_eq!(status, 200);
        assert_eq!(body["name"], "Second Shooter");

        let (status, body) = app
            .patch(
                &format!("/api/v1/job-roles/{id}"),
                json!({ "default_rate": null, "active": false }),
            )
            .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["default_rate"], Value::Null);
        assert_eq!(body["active"], false);

        let (status, body) = app.get("/api/v1/job-roles").await;
        assert_eq!(status, 200);
        assert!(body.as_array().unwrap().is_empty());
        let (status, body) = app.get("/api/v1/job-roles?include_inactive=true").await;
        assert_eq!(status, 200);
        assert_eq!(body.as_array().unwrap().len(), 1);
        let (status, body) = app.get("/api/v1/job-roles?include_inactive=false").await;
        assert_eq!(status, 200);
        assert!(body.as_array().unwrap().is_empty());
    }

    #[tokio::test]
    async fn duplicate_name_is_409() {
        let app = TestApp::new().await;
        let (status, _) = app.post("/api/v1/job-roles", sample("Cashier")).await;
        assert_eq!(status, 201);
        let (status, body) = app.post("/api/v1/job-roles", sample("CASHIER")).await;
        assert_eq!(status, 409, "{body}");
        assert_eq!(body["error"]["code"], "conflict");
    }

    #[tokio::test]
    async fn invalid_input_is_422_with_field_names() {
        let app = TestApp::new().await;
        let (status, body) = app
            .post(
                "/api/v1/job-roles",
                json!({
                    "name": "",
                    "default_pay_basis": "hourly",
                    "default_rate": -1,
                    "eligibility": "both",
                    "workers_comp_code": "88a0",
                    "flsa_exempt_eligible": true
                }),
            )
            .await;
        assert_eq!(status, 422, "{body}");
        assert_eq!(body["error"]["code"], "validation");
        assert_eq!(
            error_fields(&body),
            [
                "name",
                "default_rate",
                "workers_comp_code",
                "flsa_exempt_eligible"
            ]
        );
    }

    #[tokio::test]
    async fn bad_list_flag_is_422() {
        let app = TestApp::new().await;
        let (status, body) = app.get("/api/v1/job-roles?include_inactive=maybe").await;
        assert_eq!(status, 422);
        assert_eq!(error_fields(&body), ["include_inactive"]);
    }

    #[tokio::test]
    async fn unknown_id_is_404_and_bad_token_is_401() {
        let app = TestApp::new().await;
        let (status, body) = app
            .get(&format!("/api/v1/job-roles/{}", hrms_core::ids::new_id()))
            .await;
        assert_eq!(status, 404, "{body}");
        let (status, _) = app.get_as("/api/v1/job-roles", "hrms_bad").await;
        assert_eq!(status, 401);
    }

    #[tokio::test]
    async fn manager_cannot_write() {
        let app = TestApp::new().await;
        let token = app.token_for(&["manager"]).await;
        let (status, body) = app
            .post_as("/api/v1/job-roles", &token, sample("Cashier"))
            .await;
        assert_eq!(status, 403, "{body}");
        assert_eq!(body["error"]["code"], "forbidden");
        let (status, _) = app.get_as("/api/v1/job-roles", &token).await;
        assert_eq!(status, 200);
    }

    #[tokio::test]
    async fn unicode_case_variant_name_is_409_without_sqlite_text() {
        let app = TestApp::new().await;
        let (status, _) = app.post("/api/v1/job-roles", sample("Ünïcode")).await;
        assert_eq!(status, 201);
        let (status, body) = app.post("/api/v1/job-roles", sample("üNÏCODE")).await;
        assert_eq!(status, 409, "{body}");
        assert_eq!(body["error"]["message"], "name already in use");
        assert!(!body.to_string().contains("UNIQUE"), "{body}");
    }
}
