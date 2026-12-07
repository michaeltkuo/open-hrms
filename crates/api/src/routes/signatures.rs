//! E-signature records (WP-204): `GET /signatures/{id}` and the HTML certificate page.
//! Signing itself happens in the routes that own the signed document (WP-210, WP-212).
use axum::Router;
use axum::extract::{Path, State};
use axum::response::Html;
use axum::routing::get;
use hrms_core::signatures::{Signature, certificate_html};
use hrms_store::signatures as store;
use uuid::Uuid;

use crate::AppState;
use crate::error::ApiResult;
use crate::extract::Auth;

type Out<T> = ApiResult<axum::Json<T>>;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/signatures/{id}", get(get_signature))
        .route("/signatures/{id}/certificate", get(get_certificate))
}

async fn get_signature(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> Out<Signature> {
    Ok(axum::Json(store::get_signature(&s.store, &a, id).await?))
}

async fn get_certificate(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> ApiResult<Html<String>> {
    let sig = store::get_signature(&s.store, &a, id).await?;
    Ok(Html(format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">\
<title>Signature certificate</title></head><body>{}</body></html>",
        certificate_html(&sig)
    )))
}

#[cfg(test)]
mod tests {
    use crate::testing::TestApp;
    use hrms_core::ids::new_id;
    use hrms_core::signatures::SignInput;
    use hrms_store::signatures::{SignatureRecord, record_signature_in_tx};
    use uuid::Uuid;

    /// Creates a signature directly through the store (there is no sign route in this WP).
    async fn make_signature(app: &TestApp, name: &str, title: &str) -> Uuid {
        let actor = hrms_store::users::authenticate(&app.state.store, &app.token)
            .await
            .unwrap();
        let mut tx = app.state.store.begin().await.unwrap();
        let sig = record_signature_in_tx(
            &mut tx,
            &actor,
            SignatureRecord {
                organization_id: actor.organization_id,
                subject_type: "offer",
                subject_id: new_id(),
                signer_user_id: None,
                signer_name: "Ada Lovelace".into(),
                signer_email: None,
                input: SignInput {
                    typed_name: name.into(),
                    consent: true,
                },
                ip: "203.0.113.7".into(),
                user_agent: "test".into(),
                document_title: title.into(),
                document: b"letter".to_vec(),
            },
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        sig.id
    }

    #[tokio::test]
    async fn get_signature_returns_record() {
        let app = TestApp::new().await;
        let id = make_signature(&app, "Ada Lovelace", "Offer letter").await;
        let (status, body) = app.get(&format!("/api/v1/signatures/{id}")).await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["id"], id.to_string());
        assert_eq!(body["typed_name"], "Ada Lovelace");
        assert_eq!(
            body["document_sha256"],
            hrms_core::signatures::sha256_hex(b"letter")
        );
        assert!(body.get("document").is_none());

        let (status, _) = app.get(&format!("/api/v1/signatures/{}", new_id())).await;
        assert_eq!(status, 404);
    }

    #[tokio::test]
    async fn certificate_is_escaped_html() {
        let app = TestApp::new().await;
        let id = make_signature(&app, "Ada Lovelace", "<script>x</script>").await;
        let (status, body) = app
            .get(&format!("/api/v1/signatures/{id}/certificate"))
            .await;
        assert_eq!(status, 200);
        let html = body.as_str().unwrap();
        assert!(html.contains("Certificate of signature"));
        assert!(html.contains("&lt;script&gt;x&lt;/script&gt;"));
        assert!(!html.contains("<script>x"));
    }

    #[tokio::test]
    async fn routes_require_a_token() {
        let app = TestApp::new().await;
        let id = make_signature(&app, "Ada Lovelace", "Offer letter").await;
        let (status, _) = app
            .get_as(&format!("/api/v1/signatures/{id}"), "hrms_bad")
            .await;
        assert_eq!(status, 401);
    }
}
