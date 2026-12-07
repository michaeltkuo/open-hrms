//! Offers (WP-210). Thin handlers over `hrms_store::offers`. When an agent token sends or voids an
//! offer, the call is queued as a pending action for a person (PLT-8) and the response is 202.
use axum::Router;
use axum::extract::State;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use hrms_core::auth::{ActorType, Permission};
use hrms_core::offers::{NewOffer, Offer, OfferStatus, UpdateOffer};
use hrms_core::{Error, FieldError};
use hrms_store::offers as store;
use hrms_store::pending as pending_store;
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use crate::AppState;
use crate::error::ApiResult;
use crate::extract::{Auth, Json, Path, Query};
use crate::pending_registry::{OFFER_SEND, OFFER_VOID};

type Out<T> = ApiResult<axum::Json<T>>;
type Created<T> = ApiResult<(StatusCode, axum::Json<T>)>;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/offers", get(list_offers).post(create_offer))
        .route("/offers/{id}", get(get_offer).patch(update_offer))
        .route("/offers/{id}/letter", get(get_letter))
        .route("/offers/{id}/send", post(send_offer))
        .route("/offers/{id}/void", post(void_offer))
}

/// Query string for `GET /offers`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListQuery {
    status: Option<OfferStatus>,
}

/// Body of `POST /offers/{id}/void`. The reason is required; the store checks it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VoidBody {
    reason: Option<String>,
}

async fn list_offers(
    State(s): State<AppState>,
    Auth(a): Auth,
    Query(q): Query<ListQuery>,
) -> Out<Vec<Offer>> {
    Ok(axum::Json(
        store::list_offers(&s.store, &a, q.status).await?,
    ))
}

async fn create_offer(
    State(s): State<AppState>,
    Auth(a): Auth,
    Json(i): Json<NewOffer>,
) -> Created<Offer> {
    Ok((
        StatusCode::CREATED,
        axum::Json(store::create_offer(&s.store, &a, i).await?),
    ))
}

async fn get_offer(State(s): State<AppState>, Auth(a): Auth, Path(id): Path<Uuid>) -> Out<Offer> {
    Ok(axum::Json(store::get_offer(&s.store, &a, id).await?))
}

async fn update_offer(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    Json(i): Json<UpdateOffer>,
) -> Out<Offer> {
    Ok(axum::Json(store::update_offer(&s.store, &a, id, i).await?))
}

/// The letter as `text/html`: the frozen letter once sent, otherwise a preview of the draft.
async fn get_letter(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> ApiResult<Response> {
    let html = store::preview_letter(&s.store, &a, id).await?;
    Ok(([(header::CONTENT_TYPE, "text/html; charset=utf-8")], html).into_response())
}

/// Sends a draft. An agent token queues the send for a person instead (202).
async fn send_offer(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
) -> ApiResult<Response> {
    if a.actor_type == ActorType::Agent {
        a.require(Permission::OffersWrite)?;
        let offer = store::get_offer(&s.store, &a, id).await?;
        if offer.status != OfferStatus::Draft {
            return Err(Error::Conflict("only a draft offer can be sent".into()).into());
        }
        let summary = format!(
            "Send offer to {} {} starting {}",
            offer.candidate_first_name, offer.candidate_last_name, offer.start_date
        );
        let pending = pending_store::create_pending(
            &s.store,
            &a,
            OFFER_SEND,
            &summary,
            json!({ "id": id }),
            Permission::OffersWrite,
        )
        .await?;
        return Ok((StatusCode::ACCEPTED, axum::Json(pending)).into_response());
    }
    Ok(axum::Json(store::send_offer(&s.store, &a, id).await?).into_response())
}

/// Voids a draft or sent offer. An agent token queues the void for a person instead (202).
async fn void_offer(
    State(s): State<AppState>,
    Auth(a): Auth,
    Path(id): Path<Uuid>,
    Json(b): Json<VoidBody>,
) -> ApiResult<Response> {
    let reason = b.reason.unwrap_or_default();
    if a.actor_type == ActorType::Agent {
        a.require(Permission::OffersWrite)?;
        if reason.trim().is_empty() {
            return Err(Error::Validation(vec![FieldError::new("reason", "is required")]).into());
        }
        let offer = store::get_offer(&s.store, &a, id).await?;
        if !matches!(offer.status, OfferStatus::Draft | OfferStatus::Sent) {
            return Err(Error::Conflict("only a draft or sent offer can be voided".into()).into());
        }
        let summary = format!(
            "Void offer to {} {}: {}",
            offer.candidate_first_name,
            offer.candidate_last_name,
            reason.trim()
        );
        let pending = pending_store::create_pending(
            &s.store,
            &a,
            OFFER_VOID,
            &summary,
            json!({ "id": id, "reason": reason }),
            Permission::OffersWrite,
        )
        .await?;
        return Ok((StatusCode::ACCEPTED, axum::Json(pending)).into_response());
    }
    Ok(axum::Json(store::void_offer(&s.store, &a, id, reason).await?).into_response())
}

#[cfg(test)]
pub(crate) mod tests {
    use crate::testing::TestApp;
    use chrono::{Days, Utc};
    use serde_json::json;

    /// Creates an employer, a location, a job role and an offer-letter template, then a draft offer
    /// for `email`. Returns the offer id.
    pub(crate) async fn seed_offer(app: &TestApp, email: &str) -> String {
        let address = json!({ "line1": "1 Main St", "city": "Orlando", "state": "FL", "postal_code": "32801" });
        let (s, employer) = app
            .post(
                "/api/v1/legal-employers",
                json!({ "name": "Studio LLC", "address": address }),
            )
            .await;
        assert_eq!(s, 201, "{employer}");
        let employer_id = employer["id"].as_str().unwrap();
        let (s, location) = app
            .post(
                "/api/v1/work-locations",
                json!({ "legal_employer_id": employer_id, "name": "HQ", "address": address, "time_zone": "America/New_York" }),
            )
            .await;
        assert_eq!(s, 201, "{location}");
        let (s, role) = app
            .post(
                "/api/v1/job-roles",
                json!({ "name": "Photographer", "default_pay_basis": "hourly", "eligibility": "both" }),
            )
            .await;
        assert_eq!(s, 201, "{role}");
        let role_id = role["id"].as_str().unwrap();
        let (s, template) = app
            .post(
                "/api/v1/templates",
                json!({ "kind": "offer_letter", "name": "Standard", "body": "# Offer\n\nDear {{ candidate.full_name }},\n\n{{ offer.pay_terms_html }}" }),
            )
            .await;
        assert_eq!(s, 201, "{template}");
        let today = Utc::now().date_naive();
        let (s, offer) = app
            .post(
                "/api/v1/offers",
                json!({
                    "candidate_first_name": "Ada",
                    "candidate_last_name": "Lovelace",
                    "candidate_email": email,
                    "worker_type": "employee",
                    "flsa_status": "non_exempt",
                    "legal_employer_id": employer_id,
                    "home_location_id": location["id"],
                    "template_id": template["id"],
                    "role_ids": [role_id],
                    "pay_lines": [{ "role_id": role_id, "basis": "hourly", "amount": 2500, "overtime_eligible": false }],
                    "start_date": (today + Days::new(30)).to_string(),
                    "expires_on": (today + Days::new(20)).to_string()
                }),
            )
            .await;
        assert_eq!(s, 201, "{offer}");
        offer["id"].as_str().unwrap().to_string()
    }

    /// Creates a user with the given access roles and an agent token for them.
    pub(crate) async fn agent_token(app: &TestApp, roles: &[&str]) -> String {
        let email = format!("{}@test.dev", hrms_core::ids::new_id());
        let (s, u) = app
            .post(
                "/api/v1/users",
                json!({ "email": email, "display_name": "Bot", "roles": roles }),
            )
            .await;
        assert_eq!(s, 201, "{u}");
        let (s, t) = app
            .post(
                "/api/v1/tokens",
                json!({ "user_id": u["id"], "name": "bot", "actor_type": "agent" }),
            )
            .await;
        assert_eq!(s, 201, "{t}");
        t["token"].as_str().unwrap().to_string()
    }

    /// The one-time link token from the newest offer email sent to `to`.
    pub(crate) async fn link_token(app: &TestApp, to: &str) -> String {
        let body: String = sqlx::query_scalar(
            "SELECT body FROM email_outbox WHERE to_address = ? ORDER BY created_at DESC, id DESC",
        )
        .bind(to)
        .fetch_one(&app.state.store.pool)
        .await
        .unwrap();
        let start = body.find("/o/").expect("link in email") + 3;
        body[start..start + 64].to_string()
    }

    #[tokio::test]
    async fn offer_routes_over_http() {
        let app = TestApp::new().await;
        let id = seed_offer(&app, "ada@example.com").await;

        let (s, body) = app.get(&format!("/api/v1/offers/{id}")).await;
        assert_eq!(s, 200);
        assert_eq!(body["status"], "draft");
        assert_eq!(body["candidate_email"], "ada@example.com");
        assert!(
            body.get("letter_html").is_none(),
            "letter is not in the offer JSON"
        );

        let (s, body) = app
            .patch(
                &format!("/api/v1/offers/{id}"),
                json!({ "custom_clauses": "Relocation is not covered." }),
            )
            .await;
        assert_eq!(s, 200, "{body}");
        assert_eq!(body["custom_clauses"], "Relocation is not covered.");

        let (s, body) = app.get("/api/v1/offers?status=draft").await;
        assert_eq!(s, 200);
        assert_eq!(body.as_array().unwrap().len(), 1);

        let (s, body) = app.get(&format!("/api/v1/offers/{id}/letter")).await;
        assert_eq!(s, 200);
        assert!(body.as_str().unwrap().contains("Dear Ada Lovelace"));

        let (s, body) = app
            .post(&format!("/api/v1/offers/{id}/send"), json!({}))
            .await;
        assert_eq!(s, 200, "{body}");
        assert_eq!(body["status"], "sent");

        let (s, body) = app
            .patch(
                &format!("/api/v1/offers/{id}"),
                json!({ "custom_clauses": null }),
            )
            .await;
        assert_eq!(s, 409, "{body}");

        let (s, body) = app
            .post(
                &format!("/api/v1/offers/{id}/void"),
                json!({ "reason": "Role filled" }),
            )
            .await;
        assert_eq!(s, 200, "{body}");
        assert_eq!(body["status"], "void");

        let (s, body) = app.get("/api/v1/offers?status=bogus").await;
        assert_eq!(s, 422, "{body}");
        let (s, body) = app.get("/api/v1/offers/not-a-uuid").await;
        assert_eq!(s, 422, "{body}");
    }

    #[tokio::test]
    async fn create_rejects_contractor_with_employee_template_over_http() {
        let app = TestApp::new().await;
        let id = seed_offer(&app, "ada@example.com").await;
        let (_, offer) = app.get(&format!("/api/v1/offers/{id}")).await;
        let body = json!({
            "candidate_first_name": "Ada",
            "candidate_last_name": "Lovelace",
            "candidate_email": "ada@example.com",
            "worker_type": "contractor",
            "contractor_entity": "individual",
            "legal_employer_id": offer["legal_employer_id"],
            "template_id": offer["template_id"],
            "role_ids": offer["role_ids"],
            "pay_lines": offer["pay_lines"],
            "start_date": offer["start_date"],
            "expires_on": offer["expires_on"]
        });
        let (s, err) = app.post("/api/v1/offers", body).await;
        assert_eq!(s, 422, "{err}");
        assert_eq!(err["error"]["fields"][0]["field"], "template_id");
    }

    #[tokio::test]
    async fn agent_send_is_queued_and_approval_sends_it() {
        let app = TestApp::new().await;
        let id = seed_offer(&app, "ada@example.com").await;
        let bot = agent_token(&app, &["hr_admin"]).await;

        let (s, pending) = app
            .post_as(&format!("/api/v1/offers/{id}/send"), &bot, json!({}))
            .await;
        assert_eq!(s, 202, "{pending}");
        assert_eq!(pending["kind"], "offer.send");
        assert_eq!(pending["status"], "pending");
        let (_, offer) = app.get(&format!("/api/v1/offers/{id}")).await;
        assert_eq!(
            offer["status"], "draft",
            "nothing is sent until a person approves"
        );

        let (s, body) = app
            .post(
                &format!(
                    "/api/v1/pending-actions/{}/approve",
                    pending["id"].as_str().unwrap()
                ),
                json!({}),
            )
            .await;
        assert_eq!(s, 200, "{body}");
        assert_eq!(body["status"], "approved");
        let (_, offer) = app.get(&format!("/api/v1/offers/{id}")).await;
        assert_eq!(offer["status"], "sent");
    }

    #[tokio::test]
    async fn agent_void_is_queued_with_its_reason() {
        let app = TestApp::new().await;
        let id = seed_offer(&app, "ada@example.com").await;
        let bot = agent_token(&app, &["hr_admin"]).await;

        let (s, pending) = app
            .post_as(&format!("/api/v1/offers/{id}/void"), &bot, json!({}))
            .await;
        assert_eq!(s, 422, "{pending}");
        let (s, pending) = app
            .post_as(
                &format!("/api/v1/offers/{id}/void"),
                &bot,
                json!({ "reason": "Budget cut" }),
            )
            .await;
        assert_eq!(s, 202, "{pending}");
        assert_eq!(pending["kind"], "offer.void");
        assert_eq!(pending["payload"]["reason"], "Budget cut");
        let (_, offer) = app.get(&format!("/api/v1/offers/{id}")).await;
        assert_eq!(offer["status"], "draft");
    }

    #[tokio::test]
    async fn agent_without_offer_permission_is_refused() {
        let app = TestApp::new().await;
        let id = seed_offer(&app, "ada@example.com").await;
        let bot = agent_token(&app, &["employee"]).await;
        let (s, _) = app
            .post_as(&format!("/api/v1/offers/{id}/send"), &bot, json!({}))
            .await;
        assert_eq!(s, 403);
    }
}
