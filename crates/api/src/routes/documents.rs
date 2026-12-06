//! WP-206: document store routes. Bytes are served raw with `nosniff` and an attachment disposition.
use axum::Router;
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::handler::Handler;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use chrono::Utc;
use hrms_core::documents::{Document, DocumentCategory, NewDocument};
use hrms_store::documents as store;
use serde::Deserialize;
use uuid::Uuid;

use crate::AppState;
use crate::error::{ApiError, ApiResult};
use crate::extract::{Auth, Json};

type Out<T> = ApiResult<axum::Json<T>>;
type Created<T> = ApiResult<(StatusCode, axum::Json<T>)>;

/// Request body limit for `POST /documents`: a 10 MB file, base64 encoded, plus JSON overhead.
const UPLOAD_BODY_LIMIT: usize = 15 * 1024 * 1024;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/documents",
            get(list_documents)
                .post(create_document.layer(DefaultBodyLimit::max(UPLOAD_BODY_LIMIT))),
        )
        .route("/documents/expiring", get(expiring_documents))
        .route("/documents/{id}", get(get_document))
        .route("/documents/{id}/content", get(get_content))
        .route("/documents/{id}/archive", post(archive_document))
}

#[derive(Deserialize)]
struct ListQuery {
    worker_id: Option<Uuid>,
    category: Option<DocumentCategory>,
    #[serde(default)]
    include_archived: bool,
}

#[derive(Deserialize)]
struct ExpiringQuery {
    #[serde(default = "default_within_days")]
    within_days: i64,
}

fn default_within_days() -> i64 {
    30
}

async fn list_documents(
    State(s): State<AppState>,
    Auth(a): Auth,
    Query(q): Query<ListQuery>,
) -> Out<Vec<Document>> {
    Ok(axum::Json(
        store::list_documents(&s.store, &a, q.worker_id, q.category, q.include_archived).await?,
    ))
}

async fn create_document(
    State(s): State<AppState>,
    Auth(a): Auth,
    Json(i): Json<NewDocument>,
) -> Created<Document> {
    Ok((
        StatusCode::CREATED,
        axum::Json(store::upload_document(&s.store, &a, i).await?),
    ))
}

async fn expiring_documents(
    State(s): State<AppState>,
    Auth(a): Auth,
    Query(q): Query<ExpiringQuery>,
) -> Out<Vec<Document>> {
    Ok(axum::Json(
        store::expiring_documents(&s.store, &a, q.within_days, Utc::now().date_naive()).await?,
    ))
}

async fn get_document(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<Document> {
    Ok(axum::Json(store::get_document(&s.store, &a, id).await?))
}

async fn get_content(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> ApiResult<Response> {
    let (d, bytes) = store::read_content(&s.store, &a, id).await?;
    // Quotes are dropped; anything outside printable ASCII becomes "_" so the header is always valid.
    let filename: String = d
        .filename
        .chars()
        .filter(|c| *c != '"')
        .map(|c| {
            if c.is_ascii_graphic() || c == ' ' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let content_type = HeaderValue::from_str(&d.content_type)
        .map_err(|e| ApiError(hrms_core::Error::internal(e)))?;
    let disposition = HeaderValue::from_str(&format!("attachment; filename=\"{filename}\""))
        .map_err(|e| ApiError(hrms_core::Error::internal(e)))?;
    let mut resp = bytes.into_response();
    let headers = resp.headers_mut();
    headers.insert(header::CONTENT_TYPE, content_type);
    headers.insert(header::CONTENT_DISPOSITION, disposition);
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    Ok(resp)
}

async fn archive_document(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<Document> {
    Ok(axum::Json(store::archive_document(&s.store, &a, id).await?))
}

#[cfg(test)]
mod tests {
    use crate::testing::TestApp;
    use axum::body::Body;
    use axum::http::{Method, Request, header};
    use hrms_core::documents::encode_base64;
    use http_body_util::BodyExt;
    use serde_json::{Value, json};
    use tower::ServiceExt;

    fn upload_body(content: &[u8]) -> Value {
        json!({
            "category": "policy",
            "title": "Handbook",
            "filename": "handbook \"2026\".txt",
            "content_type": "text/plain",
            "content_base64": encode_base64(content),
        })
    }

    #[tokio::test]
    async fn upload_then_download_content() {
        let app = TestApp::new().await;
        let (status, body) = app
            .post("/api/v1/documents", upload_body(b"hello world"))
            .await;
        assert_eq!(status, 201, "{body}");
        assert_eq!(body["size_bytes"], 11);
        assert_eq!(body["confidential"], false);
        let id = body["id"].as_str().unwrap().to_string();

        let req = Request::builder()
            .method(Method::GET)
            .uri(format!("/api/v1/documents/{id}/content"))
            .header("authorization", format!("Bearer {}", app.token))
            .body(Body::empty())
            .unwrap();
        let resp = crate::router(app.state.clone()).oneshot(req).await.unwrap();
        assert_eq!(resp.status(), 200);
        let h = resp.headers();
        assert_eq!(h[header::CONTENT_TYPE], "text/plain");
        assert_eq!(h[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
        assert_eq!(
            h[header::CONTENT_DISPOSITION],
            "attachment; filename=\"handbook 2026.txt\""
        );
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(&bytes[..], b"hello world");
    }

    #[tokio::test]
    async fn large_upload_is_accepted_under_route_limit() {
        // 3 MB is over axum's 2 MB default for JSON bodies, so this checks the route's own limit.
        let app = TestApp::new().await;
        let (status, body) = app
            .post(
                "/api/v1/documents",
                upload_body(&vec![7u8; 3 * 1024 * 1024]),
            )
            .await;
        assert_eq!(status, 201, "{body}");
        assert_eq!(body["size_bytes"], 3 * 1024 * 1024);
    }

    #[tokio::test]
    async fn validation_and_archive_over_http() {
        let app = TestApp::new().await;
        let mut bad = upload_body(b"x");
        bad["content_type"] = json!("application/x-msdownload");
        let (status, body) = app.post("/api/v1/documents", bad).await;
        assert_eq!(status, 422);
        assert_eq!(body["error"]["fields"][0]["field"], "content_type");

        let (status, body) = app.post("/api/v1/documents", upload_body(b"x")).await;
        assert_eq!(status, 201, "{body}");
        let id = body["id"].as_str().unwrap().to_string();
        let (status, body) = app
            .post(&format!("/api/v1/documents/{id}/archive"), json!({}))
            .await;
        assert_eq!(status, 200, "{body}");
        assert!(body["archived_at"].is_string());
        let (_, body) = app.get("/api/v1/documents").await;
        assert!(body.as_array().unwrap().is_empty());
        let (_, body) = app.get("/api/v1/documents?include_archived=true").await;
        assert_eq!(body.as_array().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn payroll_admin_gets_403_on_confidential_content() {
        let app = TestApp::new().await;
        let (status, body) = app
            .post(
                "/api/v1/documents",
                json!({
                    "category": "i9", "title": "I-9", "filename": "i9.pdf",
                    "content_type": "application/pdf", "content_base64": encode_base64(b"%PDF"),
                }),
            )
            .await;
        assert_eq!(status, 201, "{body}");
        let id = body["id"].as_str().unwrap().to_string();
        let payroll = app.token_for(&["payroll_admin"]).await;
        let (status, body) = app
            .request(
                Method::GET,
                &format!("/api/v1/documents/{id}/content"),
                &payroll,
                None,
            )
            .await;
        assert_eq!(status, 403, "{body}");
        let (status, _) = app
            .request(
                Method::GET,
                &format!("/api/v1/documents/{id}/content"),
                &app.token,
                None,
            )
            .await;
        assert_eq!(status, 200);
    }

    #[tokio::test]
    async fn expiring_defaults_to_thirty_days() {
        let app = TestApp::new().await;
        let (status, _) = app.get("/api/v1/documents/expiring").await;
        assert_eq!(status, 200);
        let (status, body) = app.get("/api/v1/documents/expiring?within_days=-5").await;
        assert_eq!(status, 422, "{body}");
    }
}
