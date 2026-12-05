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
