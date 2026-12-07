//! WP-504: training items, assignments, completions, standing and expiry (TRN-1..3).
//! Thin handlers over `hrms_store::training`. Expiry checks use today's date in UTC.
use axum::Router;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, patch, post};
use chrono::{NaiveDate, Utc};
use hrms_core::training::*;
use hrms_store::training as store;
use serde::Deserialize;
use uuid::Uuid;

use crate::AppState;
use crate::error::ApiResult;
use crate::extract::{Auth, Json, Path, Query};

type Out<T> = ApiResult<axum::Json<T>>;
type Created<T> = ApiResult<(StatusCode, axum::Json<T>)>;

/// Default window, in days, for `GET /training/expiring`.
const DEFAULT_WITHIN_DAYS: i64 = 30;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/training-items", get(list_items).post(create_item))
        .route("/training-items/{id}", patch(update_item))
        .route("/training-assignments", get(list_assignments).post(assign))
        .route(
            "/workers/{id}/training-records",
            get(list_records).post(record_completion),
        )
        .route("/training-records/{id}/verify", post(verify_record))
        .route("/workers/{id}/training-standing", get(worker_standing))
        .route("/training/expiring", get(expiring))
        .route("/me/training", get(my_training))
        .route("/me/training-items", get(my_training_items))
}

fn today() -> NaiveDate {
    Utc::now().date_naive()
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AssignmentQuery {
    worker_id: Option<Uuid>,
    status: Option<AssignmentStatus>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ExpiringQuery {
    within_days: Option<i64>,
}

async fn list_items(State(s): State<AppState>, Auth(a): Auth) -> Out<Vec<TrainingItem>> {
    Ok(axum::Json(store::list_items(&s.store, &a).await?))
}

async fn create_item(
    State(s): State<AppState>,
    Auth(a): Auth,
    Json(i): Json<NewTrainingItem>,
) -> Created<TrainingItem> {
    Ok((
        StatusCode::CREATED,
        axum::Json(store::create_item(&s.store, &a, i).await?),
    ))
}

async fn update_item(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    Json(i): Json<UpdateTrainingItem>,
) -> Out<TrainingItem> {
    Ok(axum::Json(store::update_item(&s.store, &a, id, i).await?))
}

async fn list_assignments(
    State(s): State<AppState>,
    Auth(a): Auth,
    Query(q): Query<AssignmentQuery>,
) -> Out<Vec<Assignment>> {
    Ok(axum::Json(
        store::list_assignments(&s.store, &a, q.worker_id, q.status).await?,
    ))
}

async fn assign(
    State(s): State<AppState>,
    Auth(a): Auth,
    Json(i): Json<NewAssignment>,
) -> Created<Assignment> {
    Ok((
        StatusCode::CREATED,
        axum::Json(store::assign(&s.store, &a, i).await?),
    ))
}

async fn list_records(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(worker_id): Path<Uuid>,
) -> Out<Vec<Record>> {
    Ok(axum::Json(
        store::list_records(&s.store, &a, worker_id).await?,
    ))
}

async fn record_completion(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(worker_id): Path<Uuid>,
    Json(i): Json<NewRecord>,
) -> Created<Record> {
    Ok((
        StatusCode::CREATED,
        axum::Json(store::record_completion(&s.store, &a, worker_id, i).await?),
    ))
}

async fn verify_record(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<Record> {
    Ok(axum::Json(store::verify_record(&s.store, &a, id).await?))
}

async fn worker_standing(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(worker_id): Path<Uuid>,
) -> Out<Vec<ItemStanding>> {
    Ok(axum::Json(
        store::worker_standing(&s.store, &a, worker_id, today()).await?,
    ))
}

async fn expiring(
    State(s): State<AppState>,
    Auth(a): Auth,
    Query(q): Query<ExpiringQuery>,
) -> Out<Vec<Record>> {
    let within = q.within_days.unwrap_or(DEFAULT_WITHIN_DAYS);
    Ok(axum::Json(
        store::expiring(&s.store, &a, within, today()).await?,
    ))
}

async fn my_training(State(s): State<AppState>, Auth(a): Auth) -> Out<TrainingSummary> {
    Ok(axum::Json(store::my_training(&s.store, &a, today()).await?))
}

async fn my_training_items(
    State(s): State<AppState>,
    Auth(a): Auth,
) -> Out<Vec<store::TrainingItemChoice>> {
    Ok(axum::Json(store::my_training_items(&s.store, &a).await?))
}

#[cfg(test)]
mod tests {
    use crate::testing::TestApp;
    use hrms_core::organization::{Address, NewLegalEmployer};
    use hrms_core::workers::{FlsaStatus, NewWorker, WorkerStatus, WorkerType};
    use serde_json::{Value, json};

    /// A worker record created through the store, for the HTTP tests.
    async fn worker(app: &TestApp) -> String {
        let owner = hrms_store::users::authenticate(&app.state.store, &app.token)
            .await
            .unwrap();
        let emp = hrms_store::organization::create_legal_employer(
            &app.state.store,
            &owner,
            NewLegalEmployer {
                name: format!("Studio {}", hrms_core::ids::new_id()),
                ein: None,
                address: Address {
                    line1: "1 Main St".into(),
                    line2: None,
                    city: "Orlando".into(),
                    state: "FL".into(),
                    postal_code: "32801".into(),
                },
            },
        )
        .await
        .unwrap();
        let w = hrms_store::workers::create_worker(
            &app.state.store,
            &owner,
            NewWorker {
                legal_first_name: "Ada".into(),
                legal_middle_name: None,
                legal_last_name: "Lovelace".into(),
                preferred_name: None,
                email: None,
                phone: None,
                address: None,
                custom_fields: Default::default(),
                worker_type: WorkerType::Employee,
                status: WorkerStatus::Candidate,
                legal_employer_id: emp.id,
                home_location_id: None,
                department_id: None,
                manager_id: None,
                flsa_status: Some(FlsaStatus::NonExempt),
                contractor_entity: None,
                business_name: None,
                start_date: None,
                end_date: None,
            },
        )
        .await
        .unwrap();
        w.id.to_string()
    }

    #[tokio::test]
    async fn item_assignment_completion_and_verify_over_http() {
        let app = TestApp::new().await;
        let (status, item) = app
            .post(
                "/api/v1/training-items",
                json!({ "name": "Forklift", "kind": "certification", "valid_for_days": 365 }),
            )
            .await;
        assert_eq!(status, 201, "{item}");
        let item_id = item["id"].as_str().unwrap().to_string();
        assert_eq!(item["kind"], "certification");

        let (status, body) = app
            .patch(
                &format!("/api/v1/training-items/{item_id}"),
                json!({ "description": "Counterbalance trucks" }),
            )
            .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["description"], "Counterbalance trucks");

        let w = worker(&app).await;
        let (status, body) = app
            .post(
                "/api/v1/training-assignments",
                json!({ "worker_id": w, "item_id": item_id, "due_on": "2027-06-30" }),
            )
            .await;
        assert_eq!(status, 201, "{body}");
        assert_eq!(body["status"], "open");

        let (status, body) = app
            .post(
                &format!("/api/v1/workers/{w}/training-records"),
                json!({ "item_id": item_id, "completed_on": "2026-01-15", "certificate_number": "FK-9" }),
            )
            .await;
        assert_eq!(status, 201, "{body}");
        assert_eq!(body["expires_on"], "2027-01-15");
        assert!(body["verified_by"].is_null());
        let record_id = body["id"].as_str().unwrap().to_string();

        let (status, body) = app
            .post(
                &format!("/api/v1/training-records/{record_id}/verify"),
                json!({}),
            )
            .await;
        assert_eq!(status, 200, "{body}");
        assert!(!body["verified_by"].is_null());

        let (status, body) = app
            .get(&format!("/api/v1/workers/{w}/training-records"))
            .await;
        assert_eq!(status, 200);
        assert_eq!(body.as_array().unwrap().len(), 1);

        let (status, body) = app
            .get(&format!(
                "/api/v1/training-assignments?worker_id={w}&status=done"
            ))
            .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body.as_array().unwrap().len(), 1);

        let (status, body) = app
            .get(&format!("/api/v1/workers/{w}/training-standing"))
            .await;
        assert_eq!(status, 200, "{body}");
        assert!(
            body.as_array().unwrap().is_empty(),
            "no job roles, nothing required"
        );

        // Expires in more than 30 days from today, so the default window is empty.
        let (status, body) = app.get("/api/v1/training/expiring?within_days=30").await;
        assert_eq!(status, 200);
        assert_eq!(body, Value::Array(vec![]));
    }

    #[tokio::test]
    async fn bad_input_is_rejected_with_the_standard_shape() {
        let app = TestApp::new().await;
        let (status, body) = app
            .post(
                "/api/v1/training-items",
                json!({ "name": "Forklift", "kind": "certification", "salary": 1 }),
            )
            .await;
        assert_eq!(status, 422, "{body}");

        let (status, body) = app.get("/api/v1/training/expiring?within_days=4000").await;
        assert_eq!(status, 422, "{body}");
        assert_eq!(body["error"]["code"], "validation");

        let (status, body) = app.get("/api/v1/training-assignments?status=retired").await;
        assert_eq!(status, 422, "{body}");
    }

    #[tokio::test]
    async fn permissions_are_enforced_over_http() {
        let app = TestApp::new().await;
        let employee = app.token_for(&["employee"]).await;

        let (status, _) = app
            .request(
                axum::http::Method::GET,
                "/api/v1/training-items",
                &employee,
                None,
            )
            .await;
        assert_eq!(status, 403);

        let (status, _) = app
            .request(
                axum::http::Method::POST,
                "/api/v1/training-items",
                &employee,
                Some(json!({ "name": "Forklift", "kind": "training" })),
            )
            .await;
        assert_eq!(status, 403);

        let manager = app.token_for(&["manager"]).await;
        let (status, _) = app
            .request(
                axum::http::Method::POST,
                "/api/v1/training-items",
                &manager,
                Some(json!({ "name": "Forklift", "kind": "training" })),
            )
            .await;
        assert_eq!(status, 403);
        let (status, _) = app
            .request(
                axum::http::Method::GET,
                "/api/v1/training/expiring",
                &manager,
                None,
            )
            .await;
        assert_eq!(status, 200);

        // The owner has no worker record, so there is no "my training".
        let (status, _) = app.get("/api/v1/me/training").await;
        assert_eq!(status, 403);
    }
}
