//! Integration test (WP-106): starts the real HRMS API in-process on a local port and drives
//! the MCP server over its newline-delimited stdio framing against it.
use hrms_mcp::{ApiClient, serve};
use hrms_store::Store;
use hrms_store::users::{NewUser, init_organization};
use serde_json::{Value, json};

/// Starts the API on 127.0.0.1 with a fresh database. Returns its root URL and the owner token.
async fn start_api() -> (String, String) {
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
    let app = hrms_api::router(hrms_api::AppState { store });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (format!("http://{addr}"), owner.token)
}

/// Writes the requests as input lines, runs the server loop, and parses each reply line.
async fn exchange(client: &ApiClient, requests: &[Value]) -> Vec<Value> {
    let mut input = String::new();
    for r in requests {
        input.push_str(&r.to_string());
        input.push('\n');
    }
    let mut output: Vec<u8> = Vec::new();
    serve(client, input.as_bytes(), &mut output).await.unwrap();
    String::from_utf8(output)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

fn call(id: u64, name: &str, arguments: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call",
        "params": { "name": name, "arguments": arguments } })
}

fn text_of(reply: &Value) -> &str {
    reply["result"]["content"][0]["text"].as_str().unwrap()
}

fn address() -> Value {
    json!({ "line1": "1 Main St", "city": "Orlando", "state": "FL", "postal_code": "32801" })
}

#[tokio::test]
async fn protocol_handshake_and_whoami_over_stdio() {
    let (api_url, token) = start_api().await;
    let client = ApiClient::new(&api_url, &token).unwrap();
    let replies = exchange(
        &client,
        &[
            json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize",
                "params": { "protocolVersion": "2025-06-18" } }),
            json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
            call(2, "whoami", json!({})),
        ],
    )
    .await;

    assert_eq!(replies.len(), 2, "the notification must not get a reply");
    assert_eq!(replies[0]["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(replies[1]["id"], 2);
    assert_eq!(replies[1]["result"]["isError"], false);
    assert!(
        text_of(&replies[1]).contains("owner@test.dev"),
        "{}",
        text_of(&replies[1])
    );
}

#[tokio::test]
async fn legal_employer_create_update_and_list_through_tools() {
    let (api_url, token) = start_api().await;
    let client = ApiClient::new(&api_url, &token).unwrap();

    let replies = exchange(
        &client,
        &[
            call(
                1,
                "create_legal_employer",
                json!({ "name": "Studio LLC", "ein": "12-3456789", "address": address() }),
            ),
            // Invalid: empty name, unknown state, bad ZIP.
            call(
                2,
                "create_legal_employer",
                json!({ "name": "", "address": { "line1": "x", "city": "y", "state": "ZZ", "postal_code": "1" } }),
            ),
        ],
    )
    .await;

    assert_eq!(replies[0]["result"]["isError"], false, "{replies:?}");
    let created: Value = serde_json::from_str(text_of(&replies[0])).unwrap();
    assert_eq!(created["name"], "Studio LLC");
    let id = created["id"].as_str().unwrap().to_string();

    assert_eq!(replies[1]["result"]["isError"], true);
    assert!(
        text_of(&replies[1]).contains("name"),
        "{}",
        text_of(&replies[1])
    );

    let replies = exchange(
        &client,
        &[
            call(
                3,
                "update_legal_employer",
                json!({ "id": id, "name": "Studio Inc" }),
            ),
            call(4, "list_legal_employers", json!({})),
            call(
                5,
                "create_work_location",
                json!({ "legal_employer_id": id, "name": "Orlando Studio", "address": address(),
                    "time_zone": "America/New_York" }),
            ),
            call(6, "list_work_locations", json!({})),
            call(7, "get_audit_log", json!({ "limit": 50 })),
        ],
    )
    .await;

    assert_eq!(replies[0]["result"]["isError"], false, "{replies:?}");
    let updated: Value = serde_json::from_str(text_of(&replies[0])).unwrap();
    assert_eq!(updated["name"], "Studio Inc");

    let employers: Value = serde_json::from_str(text_of(&replies[1])).unwrap();
    assert_eq!(employers.as_array().unwrap().len(), 1);

    assert_eq!(replies[2]["result"]["isError"], false, "{replies:?}");
    let locations: Value = serde_json::from_str(text_of(&replies[3])).unwrap();
    assert_eq!(locations.as_array().unwrap().len(), 1);

    assert_eq!(replies[4]["result"]["isError"], false, "{replies:?}");
    let audit: Value = serde_json::from_str(text_of(&replies[4])).unwrap();
    assert!(
        !audit.as_array().unwrap().is_empty(),
        "writes must be audited"
    );
}

#[tokio::test]
async fn failures_are_tool_errors_not_protocol_errors() {
    let (api_url, _token) = start_api().await;

    // A token the API does not know: 401 comes back as a readable tool error.
    let bad = ApiClient::new(&api_url, "hrms_not_a_token").unwrap();
    let replies = exchange(&bad, &[call(1, "whoami", json!({}))]).await;
    assert!(replies[0].get("error").is_none(), "{replies:?}");
    assert_eq!(replies[0]["result"]["isError"], true);
    assert!(
        text_of(&replies[0]).contains("401"),
        "{}",
        text_of(&replies[0])
    );

    // An API that is not listening: also a tool error, with the URL in the message.
    let down = ApiClient::new("http://127.0.0.1:1", "hrms_x").unwrap();
    let replies = exchange(&down, &[call(2, "whoami", json!({}))]).await;
    assert_eq!(replies[0]["result"]["isError"], true);
    assert!(
        text_of(&replies[0]).contains("could not reach"),
        "{}",
        text_of(&replies[0])
    );
}

/// Calls one tool and returns the parsed API response, failing loudly on a tool error.
async fn tool(client: &ApiClient, name: &str, arguments: Value) -> Value {
    let replies = exchange(client, &[call(1, name, arguments)]).await;
    let reply = &replies[0];
    assert_eq!(
        reply["result"]["isError"],
        false,
        "{name} failed: {}",
        text_of(reply)
    );
    let text = text_of(reply);
    serde_json::from_str(
        text.strip_prefix("Pending human approval:\n")
            .unwrap_or(text),
    )
    .unwrap()
}

/// WP-108: every tool's arguments match the real handlers (tools were written from specs).
#[tokio::test]
async fn every_tool_works_against_the_real_api() {
    let (api_url, token) = start_api().await;
    let c = ApiClient::new(&api_url, &token).unwrap();

    let employer = tool(
        &c,
        "create_legal_employer",
        json!({ "name": "Studio LLC", "ein": "12-3456789", "address": address() }),
    )
    .await;
    let eid = employer["id"].as_str().unwrap();
    tool(
        &c,
        "update_legal_employer",
        json!({ "id": eid, "name": "Studio Inc" }),
    )
    .await;
    assert_eq!(
        tool(&c, "list_legal_employers", json!({})).await[0]["name"],
        "Studio Inc"
    );

    let loc = tool(&c, "create_work_location", json!({ "legal_employer_id": eid, "name": "Orlando", "address": address(), "time_zone": "America/New_York" })).await;
    assert_eq!(
        tool(&c, "list_work_locations", json!({}))
            .await
            .as_array()
            .unwrap()
            .len(),
        1
    );

    let role = tool(&c, "create_job_role", json!({ "name": "Second Shooter", "default_pay_basis": "per_event", "default_rate": 60000, "eligibility": "both" })).await;
    tool(
        &c,
        "update_job_role",
        json!({ "id": role["id"], "description": "Backup photographer" }),
    )
    .await;
    assert_eq!(
        tool(&c, "list_job_roles", json!({ "include_inactive": true }))
            .await
            .as_array()
            .unwrap()
            .len(),
        1
    );

    let dept = tool(&c, "create_department", json!({ "name": "Photography" })).await;
    assert_eq!(
        tool(&c, "list_departments", json!({})).await[0]["id"],
        dept["id"]
    );

    let worker = tool(
        &c,
        "create_worker",
        json!({
            "legal_first_name": "Ana", "legal_last_name": "Lopez", "email": "ana@example.com",
            "worker_type": "contractor", "contractor_entity": "individual",
            "legal_employer_id": eid, "home_location_id": loc["id"], "department_id": dept["id"]
        }),
    )
    .await;
    let wid = worker["id"].as_str().unwrap();
    tool(
        &c,
        "update_worker_profile",
        json!({ "id": wid, "preferred_name": "Annie" }),
    )
    .await;
    assert_eq!(
        tool(&c, "get_worker", json!({ "id": wid })).await["preferred_name"],
        "Annie"
    );
    let found = tool(
        &c,
        "list_workers",
        json!({ "q": "ana", "worker_type": "contractor", "status": "candidate" }),
    )
    .await;
    assert_eq!(found.as_array().unwrap().len(), 1);

    assert!(
        tool(&c, "list_custom_fields", json!({ "entity": "worker" }))
            .await
            .as_array()
            .unwrap()
            .is_empty()
    );
    let log = tool(
        &c,
        "get_audit_log",
        json!({ "entity_id": wid, "limit": 10 }),
    )
    .await;
    assert_eq!(log.as_array().unwrap().len(), 2);
}

/// Calls an API route that has no MCP tool (setup and workflow steps), failing on any error.
async fn raw(c: &ApiClient, method: reqwest::Method, path: &str, body: Option<Value>) -> Value {
    c.send(method, path, &[], body.as_ref())
        .await
        .unwrap_or_else(|e| panic!("{path} failed: {e}"))
        .1
}

/// Creates the records every scheduling and time test needs: an employer, a location, a job
/// role and a contractor. Returns their ids as (employer, location, role, worker).
async fn base_records(c: &ApiClient) -> (String, String, String, String) {
    let employer = tool(
        c,
        "create_legal_employer",
        json!({ "name": "Studio LLC", "address": address() }),
    )
    .await;
    let eid = employer["id"].as_str().unwrap().to_string();
    let loc = tool(
        c,
        "create_work_location",
        json!({ "legal_employer_id": eid, "name": "Orlando Studio", "address": address(),
            "time_zone": "America/New_York" }),
    )
    .await;
    let role = tool(
        c,
        "create_job_role",
        json!({ "name": "Second Shooter", "default_pay_basis": "hourly", "eligibility": "both" }),
    )
    .await;
    let worker = tool(
        c,
        "create_worker",
        json!({ "legal_first_name": "Ana", "legal_last_name": "Lopez",
            "worker_type": "contractor", "contractor_entity": "individual",
            "legal_employer_id": eid, "home_location_id": loc["id"] }),
    )
    .await;
    // Only active or onboarding workers can be assigned: hire the worker (the owner may approve).
    let wid = worker["id"].as_str().unwrap();
    let action = raw(
        c,
        reqwest::Method::POST,
        "/personnel-actions",
        Some(json!({ "worker_id": wid, "action_type": "hire",
            "effective_date": "2026-01-05", "reason_code": "new_hire",
            "change": { "status": "active", "start_date": "2026-01-05" } })),
    )
    .await;
    let action_id = action["id"].as_str().unwrap();
    raw(
        c,
        reqwest::Method::POST,
        &format!("/personnel-actions/{action_id}/approve"),
        Some(json!({})),
    )
    .await;
    (
        eid,
        loc["id"].as_str().unwrap().to_string(),
        role["id"].as_str().unwrap().to_string(),
        worker["id"].as_str().unwrap().to_string(),
    )
}

/// WP-301..303: events, shifts, publishing, assignment, offers and shift requests.
#[tokio::test]
async fn scheduling_tools_against_the_real_api() {
    let (api_url, token) = start_api().await;
    let c = ApiClient::new(&api_url, &token).unwrap();
    let (_eid, loc, role, worker) = base_records(&c).await;

    // Shifts must be in the future: offers to a started shift are refused.
    let event = tool(
        &c,
        "create_event",
        json!({ "name": "Smith Wedding", "location_id": loc, "starts_on": "2027-06-12",
            "ends_on": "2027-06-13", "notes": "Outdoor ceremony" }),
    )
    .await;
    let event_id = event["id"].as_str().unwrap().to_string();
    assert_eq!(event["name"], "Smith Wedding");

    let updated = tool(
        &c,
        "update_event",
        json!({ "id": event_id, "name": "Smith-Jones Wedding", "status": "confirmed", "notes": null }),
    )
    .await;
    assert_eq!(updated["name"], "Smith-Jones Wedding");
    assert_eq!(updated["status"], "confirmed");
    assert!(updated["notes"].is_null());

    assert_eq!(
        tool(&c, "get_event", json!({ "id": event_id })).await["id"],
        event["id"]
    );
    assert_eq!(
        tool(
            &c,
            "list_events",
            json!({ "from": "2027-06-01", "to": "2027-06-30" })
        )
        .await
        .as_array()
        .unwrap()
        .len(),
        1
    );

    let shift = tool(
        &c,
        "create_shift",
        json!({ "event_id": event_id, "location_id": loc, "role_id": role,
            "starts_at": "2027-06-12T14:00:00Z", "ends_at": "2027-06-12T22:00:00Z",
            "unpaid_break_minutes": 30, "headcount": 2, "fill_method": "assign" }),
    )
    .await;
    let shift_id = shift["id"].as_str().unwrap().to_string();
    let shift = tool(
        &c,
        "update_shift",
        json!({ "id": shift_id, "headcount": 3, "notes": "Bring the second kit" }),
    )
    .await;
    assert_eq!(shift["headcount"], 3);

    let published = tool(&c, "publish_shifts", json!({ "ids": [shift_id] })).await;
    assert_eq!(published.as_array().unwrap().len(), 1, "{published}");

    let assigned = tool(
        &c,
        "assign_shift",
        json!({ "id": shift_id, "worker_id": worker }),
    )
    .await;
    assert_eq!(assigned["worker_id"], worker, "{assigned}");
    assert_eq!(
        tool(
            &c,
            "list_shifts",
            json!({ "from": "2027-06-01", "to": "2027-06-30", "event_id": event_id,
                "worker_id": worker })
        )
        .await
        .as_array()
        .unwrap()
        .len(),
        1
    );
    tool(
        &c,
        "unassign_shift",
        json!({ "id": shift_id, "worker_id": worker }),
    )
    .await;
    assert!(
        tool(&c, "list_shifts", json!({ "worker_id": worker }))
            .await
            .as_array()
            .unwrap()
            .is_empty()
    );

    // An offer needs a current pay agreement that covers the role, which no tool creates yet, so
    // the API refuses this worker. The tool must pass that refusal back as a readable tool error.
    let replies = exchange(
        &c,
        &[call(
            7,
            "offer_shift",
            json!({ "id": shift_id, "worker_ids": [worker] }),
        )],
    )
    .await;
    assert_eq!(replies[0]["result"]["isError"], true, "{replies:?}");
    assert!(
        text_of(&replies[0]).contains("not qualified"),
        "{}",
        text_of(&replies[0])
    );

    assert!(
        tool(&c, "list_shift_requests", json!({ "status": "pending" }))
            .await
            .as_array()
            .unwrap()
            .is_empty()
    );
}

/// WP-301, 305, 306, 308: pay periods, time entries, timesheets and work logs.
#[tokio::test]
async fn time_and_pay_tools_against_the_real_api() {
    let (api_url, token) = start_api().await;
    let c = ApiClient::new(&api_url, &token).unwrap();
    let (eid, _loc, role, worker) = base_records(&c).await;

    let schedule = raw(
        &c,
        reqwest::Method::POST,
        "/pay-schedules",
        Some(
            json!({ "legal_employer_id": eid, "name": "Weekly", "frequency": "weekly",
            "anchor_start": "2026-01-05", "pay_day_offset_days": 5 }),
        ),
    )
    .await;
    let schedule_id = schedule["id"].as_str().unwrap().to_string();
    // Periods are generated from about today onward, so use a window that reaches the present.
    raw(
        &c,
        reqwest::Method::POST,
        &format!("/pay-schedules/{schedule_id}/periods"),
        Some(json!({ "through": "2030-12-31" })),
    )
    .await;
    let periods = tool(
        &c,
        "list_pay_periods",
        json!({ "schedule_id": schedule_id, "from": "2029-12-01", "to": "2030-11-30" }),
    )
    .await;
    let period_id = periods[0]["id"].as_str().unwrap().to_string();

    let entry = tool(
        &c,
        "create_time_entry",
        json!({ "worker_id": worker, "role_id": role,
            "clock_in": "2026-01-06T09:00:00Z", "clock_out": "2026-01-06T17:00:00Z",
            "breaks": [{ "start": "2026-01-06T12:00:00Z", "end": "2026-01-06T12:30:00Z", "paid": false }],
            "reason": "Forgot to clock in; confirmed by manager" }),
    )
    .await;
    assert_eq!(entry["entry"]["worker_id"], worker, "{entry}");
    assert_eq!(entry["worked_minutes"], 450, "{entry}");
    assert_eq!(
        tool(
            &c,
            "list_time_entries",
            json!({ "worker_id": worker, "from": "2026-01-01", "to": "2026-01-31" })
        )
        .await
        .as_array()
        .unwrap()
        .len(),
        1
    );

    // A missed punch without a reason is refused as a tool error, not sent to the API.
    let replies = exchange(
        &c,
        &[call(
            9,
            "create_time_entry",
            json!({ "worker_id": worker, "role_id": role,
                "clock_in": "2026-01-07T09:00:00Z", "clock_out": "2026-01-07T17:00:00Z" }),
        )],
    )
    .await;
    assert_eq!(replies[0]["result"]["isError"], true, "{replies:?}");

    // A timesheet is created on first read, then submitted through the API, then approved by the tool.
    let sheet = raw(
        &c,
        reqwest::Method::GET,
        &format!("/workers/{worker}/timesheets/{period_id}"),
        None,
    )
    .await;
    let sheet_id = sheet["timesheet"]["id"].as_str().unwrap().to_string();
    raw(
        &c,
        reqwest::Method::POST,
        &format!("/timesheets/{sheet_id}/submit"),
        None,
    )
    .await;
    let submitted = tool(
        &c,
        "list_timesheets",
        json!({ "period_id": period_id, "status": "submitted" }),
    )
    .await;
    assert_eq!(submitted.as_array().unwrap().len(), 1, "{submitted}");
    let approved = tool(&c, "approve_timesheet", json!({ "id": sheet_id })).await;
    assert_eq!(approved["status"], "approved", "{approved}");

    // A work log is submitted through the API, then listed and approved by the tool.
    let log = raw(
        &c,
        reqwest::Method::POST,
        "/work-logs",
        Some(
            json!({ "worker_id": worker, "work_date": "2026-01-07", "role_id": role,
            "description": "Edited 40 photos", "quantity": 40 }),
        ),
    )
    .await;
    let log_id = log["id"].as_str().unwrap().to_string();
    assert_eq!(
        tool(
            &c,
            "list_work_logs",
            json!({ "status": "submitted", "worker_id": worker })
        )
        .await
        .as_array()
        .unwrap()
        .len(),
        1
    );
    let decided = tool(
        &c,
        "approve_work_log",
        json!({ "id": log_id, "note": "Checked against the gallery" }),
    )
    .await;
    assert_eq!(decided["status"], "approved", "{decided}");
}

/// Creates a user with the given access roles and an agent token for them. Returns a client
/// that acts as that agent, so its calls are subject to the agent rules (approvals are queued).
async fn agent_client(c: &ApiClient, api_url: &str, email: &str, roles: &[&str]) -> ApiClient {
    let user = raw(
        c,
        reqwest::Method::POST,
        "/users",
        Some(json!({ "email": email, "display_name": "Bot", "roles": roles })),
    )
    .await;
    let token = raw(
        c,
        reqwest::Method::POST,
        "/tokens",
        Some(json!({ "user_id": user["id"], "name": "bot", "actor_type": "agent" })),
    )
    .await;
    ApiClient::new(api_url, token["token"].as_str().unwrap()).unwrap()
}

/// WP-213: minimum wage, onboarding requirements and notifications.
#[tokio::test]
async fn rules_and_notification_tools_against_the_real_api() {
    let (api_url, token) = start_api().await;
    let c = ApiClient::new(&api_url, &token).unwrap();

    let wage = tool(
        &c,
        "get_minimum_wage",
        json!({ "state": "FL", "date": "2026-09-29" }),
    )
    .await;
    assert_eq!(wage["cents"], 1400, "{wage}");
    assert_eq!(wage["effective"], "2025-09-30", "{wage}");

    let reqs = tool(
        &c,
        "get_onboarding_requirements",
        json!({ "worker_type": "employee", "state": "GA", "employee_count": 12 }),
    )
    .await;
    assert!(!reqs.is_null(), "{reqs}");

    let unread = tool(&c, "list_notifications", json!({ "unread": true })).await;
    assert!(unread.is_array(), "{unread}");

    // A missing state is refused by the API and comes back as a readable tool error.
    let replies = exchange(&c, &[call(2, "get_minimum_wage", json!({}))]).await;
    assert_eq!(replies[0]["result"]["isError"], true, "{replies:?}");
}

/// WP-213: pay agreements and pay term checks. Warnings come back but never block saving.
#[tokio::test]
async fn agreement_and_pay_term_tools_against_the_real_api() {
    let (api_url, token) = start_api().await;
    let c = ApiClient::new(&api_url, &token).unwrap();
    let (_eid, _loc, role, worker) = base_records(&c).await;

    // Checking saves nothing: the worker has no agreement until one is created.
    let check = tool(
        &c,
        "check_pay_terms",
        json!({ "worker_type": "contractor", "state": "FL", "date": "2026-01-05",
            "lines": [{ "basis": "salary", "amount": 500000 }] }),
    )
    .await;
    assert!(check["errors"].as_array().unwrap().is_empty(), "{check}");
    assert_eq!(
        check["warnings"][0]["kind"], "employee_basis_for_contractor",
        "{check}"
    );
    assert!(
        tool(&c, "list_agreements", json!({ "worker_id": worker }))
            .await
            .as_array()
            .unwrap()
            .is_empty()
    );

    let first = tool(
        &c,
        "create_agreement",
        json!({ "worker_id": worker, "effective_date": "2026-01-05",
            "lines": [{ "role_id": role, "basis": "hourly", "amount": 2500 }] }),
    )
    .await;
    assert_eq!(first["agreement"]["version"], 1, "{first}");
    assert!(first["warnings"].as_array().unwrap().is_empty(), "{first}");

    // A risky term is saved anyway and its warning is returned with the agreement.
    let second = tool(
        &c,
        "create_agreement",
        json!({ "worker_id": worker, "effective_date": "2026-06-01",
            "lines": [{ "basis": "salary", "amount": 500000 }] }),
    )
    .await;
    assert_eq!(second["agreement"]["version"], 2, "{second}");
    assert_eq!(
        second["warnings"][0]["kind"], "employee_basis_for_contractor",
        "{second}"
    );

    let listed = tool(&c, "list_agreements", json!({ "worker_id": worker })).await;
    assert_eq!(listed.as_array().unwrap().len(), 2, "{listed}");
}

/// WP-213: offers and templates. An agent's send is queued until a person approves it.
#[tokio::test]
async fn offer_and_template_tools_against_the_real_api() {
    let (api_url, token) = start_api().await;
    let c = ApiClient::new(&api_url, &token).unwrap();
    let (eid, loc, role, _worker) = base_records(&c).await;

    raw(
        &c,
        reqwest::Method::POST,
        "/templates",
        Some(json!({ "kind": "offer_letter", "name": "Standard",
            "body": "# Offer\n\nDear {{ candidate.full_name }},\n\n{{ offer.pay_terms_html }}" })),
    )
    .await;
    let templates = tool(&c, "list_templates", json!({ "kind": "offer_letter" })).await;
    assert_eq!(templates.as_array().unwrap().len(), 1, "{templates}");
    let template_id = templates[0]["id"].clone();

    let offer = tool(
        &c,
        "create_offer",
        json!({
            "candidate_first_name": "Ada", "candidate_last_name": "Lovelace",
            "candidate_email": "ada@example.com", "worker_type": "employee",
            "flsa_status": "non_exempt", "legal_employer_id": eid, "home_location_id": loc,
            "template_id": template_id, "role_ids": [role],
            "pay_lines": [{ "role_id": role, "basis": "hourly", "amount": 2500 }],
            "start_date": "2027-07-01", "expires_on": "2027-06-15"
        }),
    )
    .await;
    let offer_id = offer["id"].as_str().unwrap().to_string();

    let updated = tool(
        &c,
        "update_offer",
        json!({ "id": offer_id, "custom_clauses": "Studio provides equipment." }),
    )
    .await;
    assert_eq!(
        updated["custom_clauses"], "Studio provides equipment.",
        "{updated}"
    );
    assert_eq!(
        tool(&c, "get_offer", json!({ "id": offer_id })).await["status"],
        "draft"
    );
    assert_eq!(
        tool(&c, "list_offers", json!({ "status": "draft" }))
            .await
            .as_array()
            .unwrap()
            .len(),
        1
    );

    // The agent's send is queued: the offer stays a draft until a person approves the pending action.
    let bot = agent_client(&c, &api_url, "recruiter@test.dev", &["hr_admin"]).await;
    let replies = exchange(&bot, &[call(1, "send_offer", json!({ "id": offer_id }))]).await;
    assert!(
        text_of(&replies[0]).starts_with("Pending human approval:\n"),
        "{}",
        text_of(&replies[0])
    );
    let queued = tool(&c, "list_pending_actions", json!({ "status": "pending" })).await[0].clone();
    assert_eq!(queued["kind"], "offer.send", "{queued}");
    assert_eq!(queued["status"], "pending", "{queued}");
    assert_eq!(
        tool(&c, "get_offer", json!({ "id": offer_id })).await["status"],
        "draft"
    );

    let pending = tool(&c, "list_pending_actions", json!({ "status": "pending" })).await;
    assert_eq!(pending[0]["id"], queued["id"], "{pending}");
    raw(
        &c,
        reqwest::Method::POST,
        &format!(
            "/pending-actions/{}/approve",
            queued["id"].as_str().unwrap()
        ),
        Some(json!({})),
    )
    .await;
    assert_eq!(
        tool(&c, "get_offer", json!({ "id": offer_id })).await["status"],
        "sent"
    );
}

/// WP-213: onboarding checklists and tasks, policies and document metadata.
#[tokio::test]
async fn onboarding_policy_and_document_tools_against_the_real_api() {
    let (api_url, token) = start_api().await;
    let c = ApiClient::new(&api_url, &token).unwrap();
    let (eid, loc, _role, _worker) = base_records(&c).await;

    // A new employee in the same state starts as a candidate, which can begin onboarding.
    let hire = tool(
        &c,
        "create_worker",
        json!({ "legal_first_name": "Ben", "legal_last_name": "Diaz", "email": "ben@example.com",
            "worker_type": "employee", "flsa_status": "non_exempt",
            "legal_employer_id": eid, "home_location_id": loc }),
    )
    .await;
    let hire_id = hire["id"].as_str().unwrap().to_string();
    let checklist = raw(
        &c,
        reqwest::Method::POST,
        &format!("/workers/{hire_id}/onboarding"),
        Some(json!({ "start_date": "2027-07-01" })),
    )
    .await;

    let open = tool(&c, "list_onboarding", json!({})).await;
    assert_eq!(open.as_array().unwrap().len(), 1, "{open}");
    let got = tool(&c, "get_onboarding", json!({ "worker_id": hire_id })).await;
    assert_eq!(got["id"], checklist["id"], "{got}");

    let task = tool(
        &c,
        "add_onboarding_task",
        json!({ "checklist_id": checklist["id"], "title": "Sign the handbook receipt",
            "assignee": "worker", "required": true, "due_date": "2027-06-30" }),
    )
    .await;
    assert_eq!(task["title"], "Sign the handbook receipt", "{task}");

    let policy = tool(
        &c,
        "create_policy",
        json!({ "title": "Remote work", "body": "Work from the studio.",
            "worker_types": ["employee"], "required_at_onboarding": false, "requires_signature": false }),
    )
    .await;
    assert_eq!(policy["title"], "Remote work", "{policy}");
    assert_eq!(
        tool(&c, "list_policies", json!({}))
            .await
            .as_array()
            .unwrap()
            .len(),
        1
    );

    // Document records are listed as metadata; this worker has none yet.
    assert!(
        tool(
            &c,
            "list_documents",
            json!({ "worker_id": hire_id, "category": "tax_form" })
        )
        .await
        .as_array()
        .unwrap()
        .is_empty()
    );
}

/// WP-213: personnel actions. An agent's request is pending, and its approval is queued for a person.
#[tokio::test]
async fn personnel_action_tools_against_the_real_api() {
    let (api_url, token) = start_api().await;
    let c = ApiClient::new(&api_url, &token).unwrap();
    let (eid, loc, _role, _worker) = base_records(&c).await;
    let candidate = tool(
        &c,
        "create_worker",
        json!({ "legal_first_name": "Cy", "legal_last_name": "Park", "email": "cy@example.com",
            "worker_type": "employee", "flsa_status": "non_exempt",
            "legal_employer_id": eid, "home_location_id": loc }),
    )
    .await;
    let cid = candidate["id"].as_str().unwrap().to_string();

    let bot = agent_client(&c, &api_url, "hr-bot@test.dev", &["hr_admin"]).await;
    let request = tool(
        &bot,
        "request_personnel_action",
        json!({ "worker_id": cid, "action_type": "hire", "effective_date": "2026-01-05",
            "reason_code": "new_hire", "change": { "status": "active", "start_date": "2026-01-05" } }),
    )
    .await;
    let action_id = request["id"].as_str().unwrap().to_string();
    assert_eq!(request["status"], "pending", "{request}");

    let listed = tool(
        &c,
        "list_personnel_actions",
        json!({ "worker_id": cid, "status": "pending" }),
    )
    .await;
    assert_eq!(listed.as_array().unwrap().len(), 1, "{listed}");

    // The agent's approval is queued as a pending action, and the worker stays a candidate.
    let queued = tool(&bot, "approve_personnel_action", json!({ "id": action_id })).await;
    assert_eq!(queued["status"], "pending", "{queued}");
    assert_eq!(
        tool(&c, "get_worker", json!({ "id": cid })).await["status"],
        "candidate"
    );
    let pending = tool(&c, "list_pending_actions", json!({ "status": "pending" })).await;
    assert_eq!(pending[0]["id"], queued["id"], "{pending}");

    // A person approves the queued action, which applies the hire.
    raw(
        &c,
        reqwest::Method::POST,
        &format!(
            "/pending-actions/{}/approve",
            queued["id"].as_str().unwrap()
        ),
        Some(json!({})),
    )
    .await;
    assert_eq!(
        tool(&c, "get_worker", json!({ "id": cid })).await["status"],
        "active"
    );
}

/// The import tool is a dry run whatever the caller sends: nobody is created.
#[tokio::test]
async fn import_tool_is_always_a_dry_run() {
    let (api_url, token) = start_api().await;
    let c = ApiClient::new(&api_url, &token).unwrap();
    let employer = tool(
        &c,
        "create_legal_employer",
        json!({ "name": "Studio LLC", "address": address() }),
    )
    .await;
    let csv =
        "legal_first_name,legal_last_name,email,start_date\nAna,Lopez,ana@test.dev,2026-01-05\n";
    let report = tool(
        &c,
        "import_workers_dry_run",
        json!({ "profile": "open_hrms", "csv": csv, "legal_employer_id": employer["id"],
            "default_worker_type": "contractor", "dry_run": false }),
    )
    .await;
    assert_eq!(report["dry_run"], true, "{report}");
    assert_eq!(report["created"], 0, "{report}");
    let workers = tool(&c, "list_workers", json!({})).await;
    assert_eq!(workers.as_array().map(Vec::len), Some(0), "{workers}");
}

/// WP-409: time off (types, holidays, balances, requests, calendar) against the real API.
#[tokio::test]
async fn time_off_tools_against_the_real_api() {
    let (api_url, token) = start_api().await;
    let c = ApiClient::new(&api_url, &token).unwrap();
    let (eid, _loc, _role, worker) = base_records(&c).await;

    let vacation = raw(
        &c,
        reqwest::Method::POST,
        "/time-off/types",
        Some(json!({ "name": "Vacation", "code": "VAC" })),
    )
    .await;
    let type_id = vacation["id"].as_str().unwrap().to_string();
    assert_eq!(
        tool(&c, "list_time_off_types", json!({})).await[0]["name"],
        "Vacation"
    );

    raw(
        &c,
        reqwest::Method::POST,
        "/holidays",
        Some(json!({ "legal_employer_id": eid, "date": "2030-07-04", "name": "Independence Day" })),
    )
    .await;
    let holidays = tool(&c, "list_holidays", json!({ "year": 2030 })).await;
    assert_eq!(holidays.as_array().unwrap().len(), 1, "{holidays}");

    // Grant 24 hours: enough for both requests below (960 + 480 minutes).
    raw(
        &c,
        reqwest::Method::POST,
        &format!("/workers/{worker}/time-off/adjust"),
        Some(json!({ "type_id": type_id, "minutes": 1440, "note": "Opening balance" })),
    )
    .await;
    let balances = tool(
        &c,
        "get_time_off_balances",
        json!({ "id": worker, "on": "2030-12-31" }),
    )
    .await;
    assert!(balances.is_array(), "{balances}");
    assert!(balances.to_string().contains("1440"), "{balances}");

    let first = tool(
        &c,
        "create_time_off_request",
        json!({ "worker_id": worker, "type_id": type_id,
            "days": [{ "date": "2030-03-04", "minutes": 480 }, { "date": "2030-03-05", "minutes": 480 }],
            "note": "Family trip" }),
    )
    .await;
    let first_id = first["id"].as_str().unwrap().to_string();
    assert_eq!(first["status"], "pending", "{first}");

    let second = tool(
        &c,
        "create_time_off_request",
        json!({ "worker_id": worker, "type_id": type_id,
            "days": [{ "date": "2030-04-01", "minutes": 480 }] }),
    )
    .await;
    let second_id = second["id"].as_str().unwrap().to_string();

    let pending = tool(
        &c,
        "list_time_off_requests",
        json!({ "status": "pending", "worker_id": worker }),
    )
    .await;
    assert_eq!(pending.as_array().unwrap().len(), 2, "{pending}");

    let denied = tool(
        &c,
        "deny_time_off_request",
        json!({ "id": second_id, "note": "Coverage is short that week" }),
    )
    .await;
    assert_eq!(denied["status"], "denied", "{denied}");

    // Denial without a note is refused by the API as a tool error.
    let replies = exchange(
        &c,
        &[call(3, "deny_time_off_request", json!({ "id": first_id }))],
    )
    .await;
    assert_eq!(replies[0]["result"]["isError"], true, "{replies:?}");

    let approved = tool(
        &c,
        "approve_time_off_request",
        json!({ "id": first_id, "note": "Enjoy" }),
    )
    .await;
    assert_eq!(approved["status"], "approved", "{approved}");

    let calendar = tool(
        &c,
        "time_off_calendar",
        json!({ "from": "2030-03-01", "to": "2030-03-31" }),
    )
    .await;
    assert_eq!(calendar.as_array().unwrap().len(), 1, "{calendar}");
}

/// WP-409: pay schedules, pay runs, pay inputs, contractor payments and the year-end summary.
#[tokio::test]
async fn pay_and_year_end_tools_against_the_real_api() {
    let (api_url, token) = start_api().await;
    let c = ApiClient::new(&api_url, &token).unwrap();
    let (eid, _loc, _role, worker) = base_records(&c).await;

    let schedule = raw(
        &c,
        reqwest::Method::POST,
        "/pay-schedules",
        Some(
            json!({ "legal_employer_id": eid, "name": "Biweekly", "frequency": "weekly",
            "anchor_start": "2026-01-05", "pay_day_offset_days": 5 }),
        ),
    )
    .await;
    let schedule_id = schedule["id"].as_str().unwrap().to_string();
    assert_eq!(
        tool(&c, "list_pay_schedules", json!({})).await[0]["id"],
        schedule_id
    );
    raw(
        &c,
        reqwest::Method::POST,
        &format!("/pay-schedules/{schedule_id}/periods"),
        Some(json!({ "through": "2030-12-31" })),
    )
    .await;
    let periods = tool(
        &c,
        "list_pay_periods",
        json!({ "schedule_id": schedule_id, "from": "2029-12-01", "to": "2030-11-30" }),
    )
    .await;
    let period_id = periods[0]["id"].as_str().unwrap().to_string();

    let run = tool(
        &c,
        "create_pay_run",
        json!({ "pay_period_id": period_id, "notes": "First run" }),
    )
    .await;
    let run_id = run["id"].as_str().unwrap().to_string();
    assert_eq!(run["status"], "draft", "{run}");
    assert_eq!(
        tool(
            &c,
            "list_pay_runs",
            json!({ "pay_period_id": period_id, "status": "draft" })
        )
        .await
        .as_array()
        .unwrap()
        .len(),
        1
    );
    let built = tool(&c, "build_pay_run", json!({ "id": run_id })).await;
    assert!(built["workers"].is_array(), "{built}");
    let fetched = tool(&c, "get_pay_run", json!({ "id": run_id })).await;
    assert_eq!(fetched["id"], run_id, "{fetched}");

    let bonus = tool(
        &c,
        "create_pay_input",
        json!({ "worker_id": worker, "date": "2030-01-10",
            "kind": { "type": "bonus", "discretionary": false },
            "amount": 5000, "note": "Referral bonus" }),
    )
    .await;
    assert_eq!(bonus["status"], "submitted", "{bonus}");
    assert_eq!(
        tool(
            &c,
            "list_pay_inputs",
            json!({ "worker_id": worker, "status": "submitted" })
        )
        .await
        .as_array()
        .unwrap()
        .len(),
        1
    );
    // A commission sale must not carry an amount: refused as a tool error.
    let replies = exchange(
        &c,
        &[call(
            4,
            "create_pay_input",
            json!({ "worker_id": worker, "date": "2030-01-10", "amount": 100,
                "kind": { "type": "commission_sale", "basis": "booked", "revenue": 50000, "reference": "INV-1" } }),
        )],
    )
    .await;
    assert_eq!(replies[0]["result"]["isError"], true, "{replies:?}");

    let payment = tool(
        &c,
        "record_contractor_payment",
        json!({ "worker_id": worker, "legal_employer_id": eid, "paid_on": "2026-01-15",
            "amount": 25000, "method": "ach", "reference": "ACH-1001", "reportable_1099": true }),
    )
    .await;
    assert_eq!(payment["amount"], 25000, "{payment}");
    assert_eq!(
        tool(
            &c,
            "list_contractor_payments",
            json!({ "worker_id": worker, "from": "2026-01-01", "to": "2026-12-31" })
        )
        .await
        .as_array()
        .unwrap()
        .len(),
        1
    );

    let summary = tool(&c, "year_end_summary", json!({ "year": 2030 })).await;
    assert_eq!(summary["tax_year"], 2030, "{summary}");
}

/// WP-510: goals, one-on-ones and feedback notes against the real API. A contractor cannot get
/// employee-only note kinds, and a check-in outside 0 to 100 is refused.
#[tokio::test]
async fn goal_one_on_one_and_feedback_tools_against_the_real_api() {
    let (api_url, token) = start_api().await;
    let c = ApiClient::new(&api_url, &token).unwrap();
    let (_eid, _loc, _role, worker) = base_records(&c).await;

    let goal = tool(
        &c,
        "create_goal",
        json!({ "id": worker, "title": "Shoot 20 weddings", "due": "2027-12-31" }),
    )
    .await;
    let goal_id = goal["id"].as_str().unwrap().to_string();
    assert_eq!(goal["title"], "Shoot 20 weddings", "{goal}");
    assert_eq!(goal["status"], "active", "{goal}");

    let check = tool(
        &c,
        "add_goal_check_in",
        json!({ "id": goal_id, "note": "Halfway there", "progress_percent": 50 }),
    )
    .await;
    assert_eq!(check["progress_percent"], 50, "{check}");
    assert_eq!(
        tool(&c, "list_goals", json!({ "id": worker }))
            .await
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let replies = exchange(
        &c,
        &[call(
            2,
            "add_goal_check_in",
            json!({ "id": goal_id, "note": "Too much", "progress_percent": 150 }),
        )],
    )
    .await;
    assert_eq!(replies[0]["result"]["isError"], true, "{replies:?}");

    let meeting = tool(
        &c,
        "create_one_on_one",
        json!({ "id": worker, "held_on": "2026-03-02", "notes": "Discussed the season",
            "shared": true, "action_items": [{ "text": "Send the contract", "owner": "manager" }],
            "next_on": "2026-03-30" }),
    )
    .await;
    assert_eq!(meeting["shared"], true, "{meeting}");
    assert_eq!(meeting["action_items"][0]["owner"], "manager", "{meeting}");
    assert_eq!(
        tool(&c, "list_one_on_ones", json!({ "id": worker }))
            .await
            .as_array()
            .unwrap()
            .len(),
        1
    );

    // The worker is a contractor: contractor_performance is allowed, praise is not.
    let note = tool(
        &c,
        "add_feedback_note",
        json!({ "id": worker, "kind": "contractor_performance", "visibility": "private",
            "body": "Delivered on time." }),
    )
    .await;
    assert_eq!(note["kind"], "contractor_performance", "{note}");
    let replies = exchange(
        &c,
        &[call(
            3,
            "add_feedback_note",
            json!({ "id": worker, "kind": "praise", "visibility": "shared", "body": "Great work." }),
        )],
    )
    .await;
    assert_eq!(replies[0]["result"]["isError"], true, "{replies:?}");
}

/// WP-510: training items, assignments, standing and expiring certifications.
#[tokio::test]
async fn training_tools_against_the_real_api() {
    let (api_url, token) = start_api().await;
    let c = ApiClient::new(&api_url, &token).unwrap();
    let (_eid, _loc, role, worker) = base_records(&c).await;

    // Standing covers the items the worker's current roles require, so pay the worker for the role.
    tool(
        &c,
        "create_agreement",
        json!({ "worker_id": worker, "effective_date": "2026-01-05",
            "lines": [{ "role_id": role, "basis": "hourly", "amount": 2500 }] }),
    )
    .await;
    let item = raw(
        &c,
        reqwest::Method::POST,
        "/training-items",
        Some(
            json!({ "name": "First aid", "kind": "certification", "valid_for_days": 365,
            "required_for_role_ids": [role] }),
        ),
    )
    .await;
    let item_id = item["id"].as_str().unwrap().to_string();
    assert_eq!(
        tool(&c, "list_training_items", json!({})).await[0]["name"],
        "First aid"
    );

    let assignment = tool(
        &c,
        "assign_training",
        json!({ "worker_id": worker, "item_id": item_id, "due_on": "2027-06-30" }),
    )
    .await;
    assert_eq!(assignment["status"], "open", "{assignment}");

    let standing = tool(&c, "training_standing", json!({ "id": worker })).await;
    assert_eq!(standing[0]["standing"], "missing", "{standing}");

    // A completion from 2020 with a one-year validity has long expired.
    raw(
        &c,
        reqwest::Method::POST,
        &format!("/workers/{worker}/training-records"),
        Some(json!({ "item_id": item_id, "completed_on": "2020-01-01" })),
    )
    .await;
    let standing = tool(&c, "training_standing", json!({ "id": worker })).await;
    assert_eq!(standing[0]["standing"], "expired", "{standing}");

    let expiring = tool(&c, "expiring_certifications", json!({ "within_days": 30 })).await;
    assert_eq!(expiring.as_array().unwrap().len(), 1, "{expiring}");
    let expiring = tool(&c, "expiring_certifications", json!({})).await;
    assert_eq!(expiring.as_array().unwrap().len(), 1, "{expiring}");
}

/// WP-510: starting, reading and listing offboardings. One open offboarding per worker.
#[tokio::test]
async fn offboarding_tools_against_the_real_api() {
    let (api_url, token) = start_api().await;
    let c = ApiClient::new(&api_url, &token).unwrap();
    let (_eid, _loc, _role, worker) = base_records(&c).await;

    assert!(
        tool(&c, "list_open_offboarding", json!({}))
            .await
            .as_array()
            .unwrap()
            .is_empty()
    );

    let started = tool(
        &c,
        "start_offboarding",
        json!({ "id": worker, "separation": "voluntary", "reason": "Moving abroad",
            "last_day": "2027-05-31", "notice_date": "2027-05-01", "rehire_eligible": true }),
    )
    .await;
    assert_eq!(started["status"], "open", "{started}");
    assert!(
        !started["tasks"].as_array().unwrap().is_empty(),
        "{started}"
    );

    let detail = tool(&c, "get_offboarding", json!({ "id": worker })).await;
    assert_eq!(detail.as_array().unwrap().len(), 1, "{detail}");
    assert_eq!(
        tool(&c, "list_open_offboarding", json!({}))
            .await
            .as_array()
            .unwrap()
            .len(),
        1
    );

    // A second open offboarding for the same worker is a conflict.
    let replies = exchange(
        &c,
        &[call(
            4,
            "start_offboarding",
            json!({ "id": worker, "separation": "other", "reason": "Again",
                "last_day": "2027-06-30" }),
        )],
    )
    .await;
    assert_eq!(replies[0]["result"]["isError"], true, "{replies:?}");
}

/// WP-510: reports return JSON tables; unknown names and missing ranges are tool errors.
#[tokio::test]
async fn report_compliance_and_terms_tools_against_the_real_api() {
    let (api_url, token) = start_api().await;
    let c = ApiClient::new(&api_url, &token).unwrap();
    let (_eid, _loc, _role, _worker) = base_records(&c).await;

    let table = tool(
        &c,
        "run_report",
        json!({ "name": "headcount", "from": "2026-01-01", "to": "2026-12-31" }),
    )
    .await;
    assert!(table["columns"].is_array(), "{table}");
    assert!(table["rows"].is_array(), "{table}");

    let replies = exchange(
        &c,
        &[call(
            5,
            "run_report",
            json!({ "name": "no-such-report", "from": "2026-01-01", "to": "2026-12-31" }),
        )],
    )
    .await;
    assert_eq!(replies[0]["result"]["isError"], true, "{replies:?}");

    let replies = exchange(&c, &[call(6, "run_report", json!({ "name": "hours" }))]).await;
    assert_eq!(replies[0]["result"]["isError"], true, "{replies:?}");

    let compliance = tool(&c, "compliance_items", json!({})).await;
    assert!(compliance["items"].is_array(), "{compliance}");

    let terms = tool(&c, "list_terms", json!({})).await;
    assert!(
        terms
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["key"] == "event"),
        "{terms}"
    );
}
