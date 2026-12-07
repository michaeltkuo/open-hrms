//! End-to-end smoke test (WP-217). One story, driven only through the HTTP router:
//! owner setup → offer sent and accepted by the candidate → invite and sign-in → onboarding →
//! hire applied → shift assigned, clocked in and out → timesheet submitted and approved →
//! pay run built and locked → worker sees the pay → pay run exported with the generic CSV profile.
//!
//! The only direct database read is the one-time link token from the outbox table: the API
//! never returns link tokens (they go out by email), so the test reads them the way the
//! existing HTTP tests do.
use axum::body::Body;
use axum::http::{Method, Request};
use chrono::{Duration, NaiveDate, Utc};
use hrms_api::AppState;
use hrms_core::exports::GENERIC_CSV_ID;
use hrms_store::Store;
use hrms_store::users::{NewUser, init_organization};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

const PASSWORD: &str = "correct horse battery";
const CANDIDATE_EMAIL: &str = "ada@example.com";

/// A response: status, the parsed JSON body (or `Null`), and the raw text for non-JSON bodies.
struct Reply {
    status: u16,
    json: Value,
    text: String,
    content_type: String,
}

/// Calls the router in-process. A fresh router is built per call, as `TestApp` does.
struct Api {
    state: AppState,
}

impl Api {
    async fn call(
        &self,
        method: Method,
        path: &str,
        token: Option<&str>,
        body: Option<Value>,
    ) -> Reply {
        let mut req = Request::builder().method(method).uri(path);
        if let Some(t) = token {
            req = req.header("authorization", format!("Bearer {t}"));
        }
        let body = match body {
            Some(b) => {
                req = req.header("content-type", "application/json");
                Body::from(b.to_string())
            }
            None => Body::empty(),
        };
        let resp = hrms_api::router(self.state.clone())
            .oneshot(req.body(body).unwrap())
            .await
            .unwrap();
        let status = resp.status().as_u16();
        let content_type = resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_string();
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        let text = String::from_utf8_lossy(&bytes).into_owned();
        let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        Reply {
            status,
            json,
            text,
            content_type,
        }
    }

    async fn post(&self, path: &str, token: &str, body: Value) -> Reply {
        self.call(Method::POST, path, Some(token), Some(body)).await
    }

    async fn post_anon(&self, path: &str, body: Value) -> Reply {
        self.call(Method::POST, path, None, Some(body)).await
    }

    async fn post_empty(&self, path: &str, token: &str) -> Reply {
        self.call(Method::POST, path, Some(token), None).await
    }

    async fn get(&self, path: &str, token: &str) -> Reply {
        self.call(Method::GET, path, Some(token), None).await
    }

    async fn get_anon(&self, path: &str) -> Reply {
        self.call(Method::GET, path, None, None).await
    }
}

/// Asserts the status and returns the reply, printing the body when the status is wrong.
fn expect(reply: Reply, status: u16, step: &str) -> Value {
    assert_eq!(
        reply.status, status,
        "{step}: expected {status}, got {} with body {}{}",
        reply.status, reply.json, reply.text
    );
    reply.json
}

/// The one-time link token in the newest email to `to`, found after `marker` (`/o/`, `/invite/`).
/// The API sends links by email and never returns them, so the test reads the outbox.
async fn link_token(store: &Store, to: &str, marker: &str) -> String {
    let body: String = sqlx::query_scalar(
        "SELECT body FROM email_outbox WHERE to_address = ? ORDER BY created_at DESC, id DESC LIMIT 1",
    )
    .bind(to)
    .fetch_one(&store.pool)
    .await
    .expect("an email was sent");
    let start = body.find(marker).expect("link in email") + marker.len();
    body[start..start + 64].to_string()
}

fn address() -> Value {
    json!({ "line1": "1 Main St", "city": "Orlando", "state": "FL", "postal_code": "32801" })
}

#[tokio::test]
async fn offer_to_pay_export_end_to_end() {
    let store = Store::memory().await.unwrap();
    let owner = init_organization(
        &store,
        "Test Org",
        NewUser {
            email: "owner@test.dev".into(),
            display_name: "Owner".into(),
            password: None,
            roles: vec![],
            worker_id: None,
        },
    )
    .await
    .unwrap();
    let api = Api {
        state: AppState {
            store: store.clone(),
        },
    };
    let hr = owner.token.as_str();
    let today = Utc::now().date_naive();
    let yesterday = today - Duration::days(1);
    let now = Utc::now();

    // 1. Owner sets up the legal employer, work location, job role, pay schedule and pay period.
    let employer = expect(
        api.post(
            "/api/v1/legal-employers",
            hr,
            json!({ "name": "Studio LLC", "ein": "12-3456789", "address": address() }),
        )
        .await,
        201,
        "create legal employer",
    );
    let employer_id = employer["id"].as_str().unwrap().to_string();

    let location = expect(
        api.post(
            "/api/v1/work-locations",
            hr,
            json!({
                "legal_employer_id": employer_id, "name": "HQ", "address": address(),
                "time_zone": "America/New_York"
            }),
        )
        .await,
        201,
        "create work location",
    );
    let location_id = location["id"].as_str().unwrap().to_string();

    let role = expect(
        api.post(
            "/api/v1/job-roles",
            hr,
            json!({ "name": "Photographer", "default_pay_basis": "hourly", "eligibility": "both" }),
        )
        .await,
        201,
        "create job role",
    );
    let role_id = role["id"].as_str().unwrap().to_string();

    // Weekly periods anchored three days ago, so the period containing today also covers the
    // day before and the day after in any time zone.
    let schedule = expect(
        api.post(
            "/api/v1/pay-schedules",
            hr,
            json!({
                "legal_employer_id": employer_id, "name": "Weekly", "frequency": "weekly",
                "anchor_start": (today - Duration::days(3)).to_string(),
                "pay_day_offset_days": 3
            }),
        )
        .await,
        201,
        "create pay schedule",
    );
    let schedule_id = schedule["id"].as_str().unwrap().to_string();

    let periods = expect(
        api.post(
            &format!("/api/v1/pay-schedules/{schedule_id}/periods"),
            hr,
            json!({ "through": (today + Duration::days(14)).to_string() }),
        )
        .await,
        200,
        "ensure pay periods",
    );
    let period = periods
        .as_array()
        .unwrap()
        .iter()
        .find(|p| {
            let start: NaiveDate = p["start_date"].as_str().unwrap().parse().unwrap();
            let end: NaiveDate = p["end_date"].as_str().unwrap().parse().unwrap();
            start <= today && today <= end
        })
        .expect("a period contains today")
        .clone();
    let period_id = period["id"].as_str().unwrap().to_string();

    // 2. Owner creates and sends an offer for an hourly employee starting today.
    expect(
        api.post(
            "/api/v1/templates",
            hr,
            json!({
                "kind": "offer_letter", "name": "Standard",
                "body": "# Offer\n\nDear {{ candidate.full_name }},\n\n{{ offer.pay_terms_html }}"
            }),
        )
        .await,
        201,
        "create offer letter template",
    );
    let template_id = expect(
        api.get("/api/v1/templates", hr).await,
        200,
        "list templates",
    )
    .as_array()
    .unwrap()
    .iter()
    .find(|t| t["kind"] == "offer_letter")
    .expect("offer letter template")["id"]
        .as_str()
        .unwrap()
        .to_string();

    let offer = expect(
        api.post(
            "/api/v1/offers",
            hr,
            json!({
                "candidate_first_name": "Ada",
                "candidate_last_name": "Lovelace",
                "candidate_email": CANDIDATE_EMAIL,
                "worker_type": "employee",
                "flsa_status": "non_exempt",
                "legal_employer_id": employer_id,
                "home_location_id": location_id,
                "template_id": template_id,
                "role_ids": [role_id],
                "pay_lines": [{ "role_id": role_id, "basis": "hourly", "amount": 2500, "overtime_eligible": false }],
                // Yesterday, not today: the work date is the location's local date (New York),
                // which can be one day behind UTC, and the agreement must cover it.
                "start_date": yesterday.to_string(),
                "expires_on": (today + Duration::days(14)).to_string()
            }),
        )
        .await,
        201,
        "create offer",
    );
    let offer_id = offer["id"].as_str().unwrap().to_string();
    assert_eq!(offer["status"], "draft");

    let sent = expect(
        api.post_empty(&format!("/api/v1/offers/{offer_id}/send"), hr)
            .await,
        200,
        "send offer",
    );
    assert_eq!(sent["status"], "sent");

    // The candidate opens the public link (no bearer token; the link token is the credential).
    let token = link_token(&store, CANDIDATE_EMAIL, "/o/").await;
    let view = expect(
        api.get_anon(&format!("/api/v1/public/offers/{token}"))
            .await,
        200,
        "candidate views offer",
    );
    assert_eq!(view["candidate_name"], "Ada Lovelace");

    // The candidate accepts with a typed-name signature. This creates the worker.
    let accepted = expect(
        api.post_anon(
            &format!("/api/v1/public/offers/{token}/accept"),
            json!({ "typed_name": "Ada Lovelace", "consent": true }),
        )
        .await,
        200,
        "candidate accepts offer",
    );
    assert!(accepted["signature_id"].is_string(), "{accepted}");
    assert!(accepted["document_id"].is_string(), "{accepted}");

    let offer = expect(
        api.get(&format!("/api/v1/offers/{offer_id}"), hr).await,
        200,
        "read accepted offer",
    );
    assert_eq!(offer["status"], "accepted");
    let worker_id = offer["worker_id"]
        .as_str()
        .expect("accepting the offer creates a worker")
        .to_string();

    // 3. Owner invites the worker. The worker sets a password and signs in.
    let invite = expect(
        api.post_empty(&format!("/api/v1/workers/{worker_id}/invite"), hr)
            .await,
        201,
        "invite worker",
    );
    assert_eq!(invite["email"], CANDIDATE_EMAIL);
    let invite_token = link_token(&store, CANDIDATE_EMAIL, "/invite/").await;
    expect(
        api.get_anon(&format!("/api/v1/public/invites/{invite_token}"))
            .await,
        200,
        "view invite",
    );
    expect(
        api.post_anon(
            &format!("/api/v1/public/invites/{invite_token}/accept"),
            json!({ "password": PASSWORD }),
        )
        .await,
        200,
        "accept invite",
    );
    let login = expect(
        api.post_anon(
            "/api/v1/auth/login",
            json!({ "email": CANDIDATE_EMAIL, "password": PASSWORD }),
        )
        .await,
        200,
        "worker signs in",
    );
    let worker_token = login["token"].as_str().unwrap().to_string();
    let me = expect(
        api.get("/api/v1/me/worker", &worker_token).await,
        200,
        "worker reads own record",
    );
    assert_eq!(me["id"], worker_id.as_str());

    // 4. The worker sees the onboarding checklist. HR waives every open task (waive needs a note).
    let checklist = expect(
        api.get("/api/v1/me/onboarding", &worker_token).await,
        200,
        "worker sees onboarding checklist",
    );
    let tasks = checklist["tasks"].as_array().unwrap();
    assert!(!tasks.is_empty(), "the checklist has tasks: {checklist}");
    assert!(tasks.iter().any(|t| t["status"] == "open"));

    let hr_checklist = expect(
        api.get(&format!("/api/v1/workers/{worker_id}/onboarding"), hr)
            .await,
        200,
        "HR reads checklist",
    );
    let open_tasks: Vec<String> = hr_checklist["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|t| t["status"] == "open")
        .map(|t| t["id"].as_str().unwrap().to_string())
        .collect();
    for task_id in &open_tasks {
        let waived = expect(
            api.post(
                &format!("/api/v1/onboarding-tasks/{task_id}/waive"),
                hr,
                json!({ "note": "Waived in the end-to-end test" }),
            )
            .await,
            200,
            "HR waives onboarding task",
        );
        assert_eq!(waived["status"], "waived");
    }

    // 5. The hire action applies. Approving it with an effective date of today applies it at once.
    let action = expect(
        api.post(
            "/api/v1/personnel-actions",
            hr,
            json!({
                "worker_id": worker_id, "action_type": "hire",
                "effective_date": today.to_string(), "reason_code": "new_hire",
                "change": { "status": "active", "start_date": yesterday.to_string() }
            }),
        )
        .await,
        201,
        "request hire",
    );
    let action_id = action["id"].as_str().unwrap().to_string();
    let approved = expect(
        api.post(
            &format!("/api/v1/personnel-actions/{action_id}/approve"),
            hr,
            json!({}),
        )
        .await,
        200,
        "approve hire",
    );
    assert_eq!(approved["status"], "applied", "{approved}");
    let worker = expect(
        api.get(&format!("/api/v1/workers/{worker_id}"), hr).await,
        200,
        "read worker after hire",
    );
    assert_eq!(worker["status"], "active");

    // 6. A published shift is assigned to the worker. The worker clocks in and out.
    let shift = expect(
        api.post(
            "/api/v1/shifts",
            hr,
            json!({
                "location_id": location_id, "role_id": role_id,
                "starts_at": (now - Duration::hours(1)).to_rfc3339(),
                "ends_at": (now + Duration::hours(7)).to_rfc3339(),
                "headcount": 1
            }),
        )
        .await,
        201,
        "create shift",
    );
    let shift_id = shift["id"].as_str().unwrap().to_string();

    let published = expect(
        api.post("/api/v1/shifts/publish", hr, json!({ "ids": [shift_id] }))
            .await,
        200,
        "publish shift",
    );
    assert_eq!(published[0]["id"], shift_id.as_str());

    expect(
        api.post(
            &format!("/api/v1/shifts/{shift_id}/assign"),
            hr,
            json!({ "worker_id": worker_id }),
        )
        .await,
        200,
        "assign shift to worker",
    );
    let my_shifts = expect(
        api.get("/api/v1/me/shifts", &worker_token).await,
        200,
        "worker sees assigned shift",
    );
    assert!(
        my_shifts
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["id"] == shift_id.as_str()),
        "{my_shifts}"
    );

    // Clock times come from the server clock, so the test cannot set them. It clocks in and out
    // for real. The resulting entry is near zero hours, so the pay in step 7 is near zero too.
    let clock_in = expect(
        api.post(
            "/api/v1/me/clock/in",
            &worker_token,
            json!({ "role_id": role_id, "shift_id": shift_id }),
        )
        .await,
        201,
        "worker clocks in",
    );
    assert!(clock_in["clock_out"].is_null(), "{clock_in}");
    let clock_out = expect(
        api.post_empty("/api/v1/me/clock/out", &worker_token).await,
        200,
        "worker clocks out",
    );
    assert!(clock_out["clock_out"].is_string(), "{clock_out}");

    // The timesheet for the period is created on first read. The worker submits, HR approves.
    let timesheet = expect(
        api.get(
            &format!("/api/v1/workers/{worker_id}/timesheets/{period_id}"),
            hr,
        )
        .await,
        200,
        "HR opens timesheet",
    );
    assert_eq!(
        timesheet["entries"].as_array().unwrap().len(),
        1,
        "the clock entry is on the timesheet: {timesheet}"
    );
    let timesheet_id = timesheet["timesheet"]["id"].as_str().unwrap().to_string();
    let submitted = expect(
        api.post_empty(
            &format!("/api/v1/timesheets/{timesheet_id}/submit"),
            &worker_token,
        )
        .await,
        200,
        "worker submits timesheet",
    );
    assert_eq!(submitted["status"], "submitted");
    let approved = expect(
        api.post_empty(&format!("/api/v1/timesheets/{timesheet_id}/approve"), hr)
            .await,
        200,
        "HR approves timesheet",
    );
    assert_eq!(approved["status"], "approved");

    // 7. Payroll creates, builds and locks the pay run. The worker sees it on /me/pay.
    let run = expect(
        api.post(
            "/api/v1/pay-runs",
            hr,
            json!({ "pay_period_id": period_id }),
        )
        .await,
        201,
        "create pay run",
    );
    let run_id = run["id"].as_str().unwrap().to_string();
    assert_eq!(run["status"], "draft");

    let built = expect(
        api.post_empty(&format!("/api/v1/pay-runs/{run_id}/build"), hr)
            .await,
        200,
        "build pay run",
    );
    assert_eq!(built["status"], "review");
    assert_eq!(built["worker_count"], 1, "{built}");

    let locked = expect(
        api.post_empty(&format!("/api/v1/pay-runs/{run_id}/lock"), hr)
            .await,
        200,
        "lock pay run",
    );
    assert_eq!(locked["status"], "locked");

    let my_pay = expect(
        api.get("/api/v1/me/pay", &worker_token).await,
        200,
        "worker reads pay",
    );
    let statements = my_pay.as_array().unwrap();
    let statement = statements
        .iter()
        .find(|p| p["pay_run_id"] == run_id.as_str())
        .expect("the worker sees the locked pay run");
    assert_eq!(statement["status"], "locked");
    assert_eq!(statement["pay_period_id"], period_id.as_str());

    // 8. Payroll exports the run with the built-in generic CSV profile.
    let profiles = expect(
        api.get("/api/v1/export-profiles", hr).await,
        200,
        "list export profiles",
    );
    assert!(
        profiles
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["id"] == GENERIC_CSV_ID.to_string().as_str()),
        "the generic CSV profile is built in: {profiles}"
    );

    let export = api
        .get(
            &format!("/api/v1/pay-runs/{run_id}/export?profile_id={GENERIC_CSV_ID}"),
            hr,
        )
        .await;
    assert_eq!(export.status, 200, "export: {}{}", export.json, export.text);
    assert!(
        export.content_type.starts_with("text/csv"),
        "content type {}",
        export.content_type
    );
    assert!(
        export.text.contains("Lovelace"),
        "the CSV names the worker: {}",
        export.text
    );
}
