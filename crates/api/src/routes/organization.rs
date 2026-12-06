//! REFERENCE SLICE (WP-000). Copy this shape for new route modules:
//! list = GET /things, create = POST /things (201), get = GET /things/{id}, update = PATCH /things/{id}.
use axum::Router;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use hrms_core::organization::*;
use hrms_store::organization as store;
use uuid::Uuid;

use crate::AppState;
use crate::error::ApiResult;
use crate::extract::{Auth, Json, Path};

type Out<T> = ApiResult<axum::Json<T>>;
type Created<T> = ApiResult<(StatusCode, axum::Json<T>)>;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/legal-employers",
            get(list_employers).post(create_employer),
        )
        .route(
            "/legal-employers/{id}",
            get(get_employer).patch(update_employer),
        )
        .route("/work-locations", get(list_locations).post(create_location))
        .route(
            "/work-locations/{id}",
            get(get_location).patch(update_location),
        )
}

async fn list_employers(State(s): State<AppState>, Auth(a): Auth) -> Out<Vec<LegalEmployer>> {
    Ok(axum::Json(store::list_legal_employers(&s.store, &a).await?))
}
async fn create_employer(
    State(s): State<AppState>,
    Auth(a): Auth,
    Json(i): Json<NewLegalEmployer>,
) -> Created<LegalEmployer> {
    Ok((
        StatusCode::CREATED,
        axum::Json(store::create_legal_employer(&s.store, &a, i).await?),
    ))
}
async fn get_employer(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<LegalEmployer> {
    Ok(axum::Json(
        store::get_legal_employer(&s.store, &a, id).await?,
    ))
}
async fn update_employer(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    Json(i): Json<UpdateLegalEmployer>,
) -> Out<LegalEmployer> {
    Ok(axum::Json(
        store::update_legal_employer(&s.store, &a, id, i).await?,
    ))
}

async fn list_locations(State(s): State<AppState>, Auth(a): Auth) -> Out<Vec<WorkLocation>> {
    Ok(axum::Json(store::list_work_locations(&s.store, &a).await?))
}
async fn create_location(
    State(s): State<AppState>,
    Auth(a): Auth,
    Json(i): Json<NewWorkLocation>,
) -> Created<WorkLocation> {
    Ok((
        StatusCode::CREATED,
        axum::Json(store::create_work_location(&s.store, &a, i).await?),
    ))
}
async fn get_location(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<WorkLocation> {
    Ok(axum::Json(
        store::get_work_location(&s.store, &a, id).await?,
    ))
}
async fn update_location(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    Json(i): Json<UpdateWorkLocation>,
) -> Out<WorkLocation> {
    Ok(axum::Json(
        store::update_work_location(&s.store, &a, id, i).await?,
    ))
}

#[cfg(test)]
mod tests {
    use crate::testing::TestApp;
    use serde_json::json;

    #[tokio::test]
    async fn employer_crud_over_http() {
        let app = TestApp::new().await;
        let (status, body) = app.post("/api/v1/legal-employers", json!({
            "name": "Studio LLC", "ein": "12-3456789",
            "address": { "line1": "1 Main St", "city": "Orlando", "state": "FL", "postal_code": "32801" }
        })).await;
        assert_eq!(status, 201, "{body}");
        let id = body["id"].as_str().unwrap().to_string();

        let (status, body) = app
            .patch(
                &format!("/api/v1/legal-employers/{id}"),
                json!({ "name": "Studio Inc" }),
            )
            .await;
        assert_eq!(status, 200);
        assert_eq!(body["name"], "Studio Inc");

        let (status, body) = app.get("/api/v1/legal-employers").await;
        assert_eq!(status, 200);
        assert_eq!(body.as_array().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn errors_have_standard_shape() {
        let app = TestApp::new().await;
        let (status, body) = app.post("/api/v1/legal-employers", json!({
            "name": "", "address": { "line1": "x", "city": "y", "state": "ZZ", "postal_code": "1" }
        })).await;
        assert_eq!(status, 422);
        assert_eq!(body["error"]["code"], "validation");
        assert_eq!(body["error"]["fields"][0]["field"], "name");

        let (status, _) = app.get_as("/api/v1/legal-employers", "hrms_bad").await;
        assert_eq!(status, 401);
    }

    #[tokio::test]
    async fn two_active_employers_with_the_same_ein_are_409() {
        let app = TestApp::new().await;
        let address = json!({ "line1": "1 Main St", "city": "Orlando", "state": "FL", "postal_code": "32801" });
        let (status, body) = app
            .post(
                "/api/v1/legal-employers",
                json!({ "name": "Studio LLC", "ein": "12-3456789", "address": address }),
            )
            .await;
        assert_eq!(status, 201, "{body}");
        let (status, body) = app
            .post(
                "/api/v1/legal-employers",
                json!({ "name": "Other LLC", "ein": "12-3456789", "address": address }),
            )
            .await;
        assert_eq!(status, 409, "{body}");
        assert_eq!(body["error"]["message"], "ein already in use");
    }
}
