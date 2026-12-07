//! MCP server (WP-106). Newline-delimited JSON-RPC 2.0 over stdio, exposing Open HRMS as
//! tools. Each tool calls the HTTP API with the token this server was started with, so
//! every action has exactly that user's permissions and is audited.
//!
//! Protocol handling (`handle_message`) is kept apart from I/O (`serve`) so it can be
//! tested without a process. Nothing but protocol messages is written to stdout.
pub mod api;
pub mod tools;

use reqwest::Method;
use serde_json::{Map, Value, json};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};

pub use api::ApiClient;
use tools::{Route, ToolDef};

/// Used when the client does not name a protocol version in `initialize`.
pub const DEFAULT_PROTOCOL_VERSION: &str = "2025-06-18";

const INSTRUCTIONS: &str = "Tools for Open HRMS, a workforce system for small US employers: \
legal employers and work locations, job roles, departments, workers, custom fields and the \
audit log. Every call runs with the permissions of the token this server was started with, \
and every change is written to the audit log. Call whoami first. Sensitive data (SSN/TIN, \
date of birth, bank details) cannot be read or written through these tools.";

const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;

/// Runs the MCP server over stdio. It calls the HTTP API at `api_url` with `token`,
/// so every tool call carries that token's permissions and is audited.
pub async fn run_stdio(api_url: String, token: String) -> anyhow::Result<()> {
    let client = ApiClient::new(&api_url, &token)?;
    serve(
        &client,
        tokio::io::BufReader::new(tokio::io::stdin()),
        tokio::io::stdout(),
    )
    .await
}

/// Reads one JSON-RPC message per line from `input` and writes each reply as one line to
/// `output`. Notifications produce no reply. Returns when `input` ends.
pub async fn serve<R, W>(client: &ApiClient, input: R, mut output: W) -> anyhow::Result<()>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut lines = input.lines();
    while let Some(line) = lines.next_line().await? {
        if line.trim().is_empty() {
            continue;
        }
        if let Some(reply) = handle_line(client, &line).await {
            let mut bytes = serde_json::to_vec(&reply)?;
            bytes.push(b'\n');
            output.write_all(&bytes).await?;
            output.flush().await?;
        }
    }
    Ok(())
}

/// Handles one line of input. Malformed JSON gets a `-32700` reply with a null id.
pub async fn handle_line(client: &ApiClient, line: &str) -> Option<Value> {
    match serde_json::from_str::<Value>(line) {
        Ok(msg) => handle_message(client, &msg).await,
        Err(e) => Some(error_response(
            Value::Null,
            PARSE_ERROR,
            &format!("parse error: {e}"),
        )),
    }
}

/// Handles one parsed JSON-RPC message. Returns the reply, or `None` for a notification
/// (a message without an `id`).
pub async fn handle_message(client: &ApiClient, msg: &Value) -> Option<Value> {
    let Some(obj) = msg.as_object() else {
        return Some(error_response(
            Value::Null,
            INVALID_REQUEST,
            "invalid request: expected a JSON object",
        ));
    };
    // Notifications never get a reply, whatever their method.
    let id = obj.get("id")?.clone();
    let Some(method) = obj.get("method").and_then(Value::as_str) else {
        return Some(error_response(
            id,
            INVALID_REQUEST,
            "invalid request: missing method",
        ));
    };
    let params = obj.get("params").cloned().unwrap_or(Value::Null);
    let outcome = match method {
        "initialize" => Ok(initialize_result(&params)),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tool_descriptions() })),
        "tools/call" => call_tool_request(client, &params).await,
        other => Err(RpcError {
            code: METHOD_NOT_FOUND,
            message: format!("method not found: {other}"),
        }),
    };
    Some(match outcome {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err(e) => error_response(id, e.code, &e.message),
    })
}

/// A JSON-RPC protocol error (as opposed to a tool error, which is a normal result).
struct RpcError {
    code: i64,
    message: String,
}

impl RpcError {
    fn invalid_params(message: impl Into<String>) -> Self {
        Self {
            code: INVALID_PARAMS,
            message: message.into(),
        }
    }
}

fn error_response(id: Value, code: i64, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": code, "message": message },
    })
}

fn initialize_result(params: &Value) -> Value {
    let version = params
        .get("protocolVersion")
        .and_then(Value::as_str)
        .unwrap_or(DEFAULT_PROTOCOL_VERSION);
    json!({
        "protocolVersion": version,
        "capabilities": { "tools": {} },
        "serverInfo": { "name": "open-hrms", "version": env!("CARGO_PKG_VERSION") },
        "instructions": INSTRUCTIONS,
    })
}

fn tool_descriptions() -> Vec<Value> {
    tools::tools()
        .into_iter()
        .map(|t| {
            json!({
                "name": t.name,
                "description": t.description,
                "inputSchema": (t.schema)(),
            })
        })
        .collect()
}

async fn call_tool_request(client: &ApiClient, params: &Value) -> Result<Value, RpcError> {
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| RpcError::invalid_params("tools/call needs a string `name`"))?;
    let tool = tools::find(name)
        .ok_or_else(|| RpcError::invalid_params(format!("unknown tool: {name}")))?;
    let args = match params.get("arguments") {
        None | Some(Value::Null) => Map::new(),
        Some(Value::Object(m)) => m.clone(),
        Some(_) => return Err(RpcError::invalid_params("`arguments` must be an object")),
    };
    // A failed call is a normal result with isError set, so the agent can read the reason.
    let (text, is_error) = match run_tool(client, tool, args).await {
        Ok((status, value)) => {
            let json = serde_json::to_string_pretty(&value).unwrap_or_else(|_| value.to_string());
            // 202: the API queued the call for a person to approve; say so before the JSON.
            let text = if status == 202 {
                format!("Pending human approval:\n{json}")
            } else {
                json
            };
            (text, false)
        }
        Err(message) => (message, true),
    };
    Ok(json!({
        "content": [{ "type": "text", "text": text }],
        "isError": is_error,
    }))
}

/// Maps the arguments onto the tool's route and calls the API. Path placeholders are
/// consumed first; what remains is the body (POST/PATCH/PUT) or the query string (GET).
async fn run_tool(
    client: &ApiClient,
    tool: ToolDef,
    mut args: Map<String, Value>,
) -> Result<(u16, Value), String> {
    // Arguments a tool fixes whatever the caller sends (e.g. the import tool is dry-run only).
    for (name, value) in tool.forced_args() {
        args.insert(name.to_string(), value);
    }
    let (method, template) = match tool.call {
        Route::Get(p) => (Method::GET, p),
        Route::Post(p) => (Method::POST, p),
        Route::Patch(p) => (Method::PATCH, p),
        Route::Put(p) => (Method::PUT, p),
    };
    let path = fill_path(template, &mut args)?;
    if method == Method::GET {
        client.send(method, &path, &query_pairs(args), None).await
    } else {
        client
            .send(method, &path, &[], Some(&Value::Object(args)))
            .await
    }
}

/// Replaces each `{name}` in `template` with the matching argument, removing it from `args`.
fn fill_path(template: &str, args: &mut Map<String, Value>) -> Result<String, String> {
    let mut out = String::new();
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        let Some(close_rel) = rest[open..].find('}') else {
            break;
        };
        let close = open + close_rel;
        out.push_str(&rest[..open]);
        let name = &rest[open + 1..close];
        let value = match args.remove(name) {
            Some(Value::String(s)) => s,
            Some(Value::Number(n)) => n.to_string(),
            _ => return Err(format!("missing required argument `{name}`")),
        };
        out.push_str(&percent_encode(&value));
        rest = &rest[close + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

/// Encodes a value for use as one path segment.
fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(b));
        } else {
            out.push('%');
            out.push(hex_digit(b >> 4));
            out.push(hex_digit(b & 0x0F));
        }
    }
    out
}

fn hex_digit(n: u8) -> char {
    char::from_digit(u32::from(n), 16)
        .unwrap_or('0')
        .to_ascii_uppercase()
}

/// Turns the remaining arguments into query parameters. Nulls are dropped.
fn query_pairs(args: Map<String, Value>) -> Vec<(String, String)> {
    args.into_iter()
        .filter_map(|(k, v)| match v {
            Value::Null => None,
            Value::String(s) => Some((k, s)),
            other => Some((k, other.to_string())),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// No test in this module reaches the network; the URL is never contacted.
    fn client() -> ApiClient {
        ApiClient::new("http://127.0.0.1:9", "hrms_test").unwrap()
    }

    async fn reply(line: &str) -> Option<Value> {
        handle_line(&client(), line).await
    }

    #[tokio::test]
    async fn initialize_echoes_version_and_advertises_tools() {
        let r = reply(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05"}}"#)
            .await
            .unwrap();
        assert_eq!(r["id"], 1);
        assert_eq!(r["result"]["protocolVersion"], "2024-11-05");
        assert!(r["result"]["capabilities"]["tools"].is_object());
        assert_eq!(r["result"]["serverInfo"]["name"], "open-hrms");
        assert_eq!(
            r["result"]["serverInfo"]["version"],
            env!("CARGO_PKG_VERSION")
        );
        assert!(!r["result"]["instructions"].as_str().unwrap().is_empty());
    }

    #[tokio::test]
    async fn initialize_defaults_protocol_version() {
        let r = reply(r#"{"jsonrpc":"2.0","id":"a","method":"initialize"}"#)
            .await
            .unwrap();
        assert_eq!(r["id"], "a");
        assert_eq!(r["result"]["protocolVersion"], DEFAULT_PROTOCOL_VERSION);
    }

    #[tokio::test]
    async fn ping_returns_empty_object() {
        let r = reply(r#"{"jsonrpc":"2.0","id":2,"method":"ping"}"#)
            .await
            .unwrap();
        assert_eq!(r["result"], json!({}));
    }

    #[tokio::test]
    async fn tools_list_describes_every_tool() {
        let r = reply(r#"{"jsonrpc":"2.0","id":3,"method":"tools/list"}"#)
            .await
            .unwrap();
        let tools = r["result"]["tools"].as_array().unwrap();
        assert!(tools.len() >= 36, "v0.1 and v0.3 tools are listed");
        let mut names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), tools.len(), "tool names must be unique");
        for t in tools {
            let name = t["name"].as_str().unwrap();
            assert!(
                !t["description"].as_str().unwrap_or("").is_empty(),
                "{name}"
            );
            assert_eq!(t["inputSchema"]["type"], "object", "{name}");
            assert!(t["inputSchema"]["properties"].is_object(), "{name}");
        }
    }

    #[tokio::test]
    async fn notifications_get_no_reply() {
        assert!(
            reply(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#)
                .await
                .is_none()
        );
        assert!(
            reply(r#"{"jsonrpc":"2.0","method":"notifications/unknown","params":{}}"#)
                .await
                .is_none()
        );
    }

    #[tokio::test]
    async fn unknown_method_is_method_not_found() {
        let r = reply(r#"{"jsonrpc":"2.0","id":4,"method":"resources/list"}"#)
            .await
            .unwrap();
        assert_eq!(r["id"], 4);
        assert_eq!(r["error"]["code"], METHOD_NOT_FOUND);
        assert!(r.get("result").is_none());
    }

    #[tokio::test]
    async fn malformed_line_is_parse_error_with_null_id() {
        let r = reply(r#"{"jsonrpc": "2.0", "id": 5,"#).await.unwrap();
        assert_eq!(r["id"], Value::Null);
        assert_eq!(r["error"]["code"], PARSE_ERROR);
    }

    #[tokio::test]
    async fn non_object_message_is_invalid_request() {
        let r = reply("[1,2]").await.unwrap();
        assert_eq!(r["id"], Value::Null);
        assert_eq!(r["error"]["code"], INVALID_REQUEST);
    }

    #[tokio::test]
    async fn unknown_tool_is_invalid_params() {
        let r = reply(r#"{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"delete_everything","arguments":{}}}"#)
            .await
            .unwrap();
        assert_eq!(r["id"], 6);
        assert_eq!(r["error"]["code"], INVALID_PARAMS);
    }

    #[tokio::test]
    async fn missing_path_argument_is_a_tool_error() {
        let r = reply(r#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"get_worker","arguments":{}}}"#)
            .await
            .unwrap();
        assert_eq!(r["result"]["isError"], true);
        let text = r["result"]["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("missing required argument `id`"), "{text}");
    }

    #[test]
    fn fill_path_consumes_placeholders_and_encodes_values() {
        let mut args = Map::new();
        args.insert("id".into(), json!("a/b c"));
        args.insert("limit".into(), json!(5));
        assert_eq!(
            fill_path("/workers/{id}", &mut args).unwrap(),
            "/workers/a%2Fb%20c"
        );
        assert_eq!(args.len(), 1, "placeholder is removed, other args stay");
        assert_eq!(fill_path("/me", &mut args).unwrap(), "/me");
    }

    #[test]
    fn query_pairs_drop_nulls_and_stringify() {
        let mut args = Map::new();
        args.insert("status".into(), json!("active"));
        args.insert("include_inactive".into(), json!(true));
        args.insert("q".into(), Value::Null);
        let mut pairs = query_pairs(args);
        pairs.sort();
        assert_eq!(
            pairs,
            vec![
                ("include_inactive".to_string(), "true".to_string()),
                ("status".to_string(), "active".to_string()),
            ]
        );
    }

    #[test]
    fn describe_error_lists_field_errors() {
        let body = json!({"error": {"code": "validation", "message": "validation failed",
            "fields": [{"field": "name", "message": "must not be empty"}]}});
        assert_eq!(
            api::describe_error(422, &body),
            "HTTP 422 validation: validation failed\n- name: must not be empty"
        );
    }
}
