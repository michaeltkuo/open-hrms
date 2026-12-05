# WP-106 MCP server

**Milestone:** v0.1 · **PRD:** §7.1 · **Depends on:** WP-000 · **Agent:** builder (haiku)

An MCP server over stdio that lets AI agents use Open HRMS. It calls the HTTP API with
the token it was started with, so every action has exactly that user's permissions and is
audited. Use an `agent` token (`POST /api/v1/tokens` with `"actor_type": "agent"`).

Started by `hrms mcp --token hrms_… --api-url http://127.0.0.1:7400`, which calls
`hrms_mcp::run_stdio(api_url, token)` (signature already fixed in `crates/mcp/src/lib.rs`).

## Files you own
- everything under `crates/mcp/` (you may add `[dev-dependencies]` there: `hrms-api`, `hrms-store`, `axum`)

No MCP SDK: implement the small protocol subset directly. It keeps the code readable and
independent of SDK churn.

## Protocol (MCP over stdio)
- Transport: newline-delimited JSON-RPC 2.0 on stdin/stdout. One JSON object per line. Never print
  anything else to stdout; logs go to stderr.
- Requests have `id`; notifications don't (never reply to a notification).
- `initialize` → `{ "protocolVersion": <client's requested version, or "2025-06-18">, "capabilities": { "tools": {} }, "serverInfo": { "name": "open-hrms", "version": <crate version> }, "instructions": "<one paragraph describing the tools>" }`
- `notifications/initialized` → no reply
- `ping` → `{}`
- `tools/list` → `{ "tools": [ { "name", "description", "inputSchema": <JSON Schema object> }, ... ] }`
- `tools/call` with `{ "name", "arguments" }` → `{ "content": [ { "type": "text", "text": <pretty JSON of the API response> } ], "isError": false }`.
  If the API returns an error status, return `isError: true` with the API error message and field errors as text
  (a tool error is a normal result, not a JSON-RPC error).
- Unknown method → JSON-RPC error `-32601`. Unknown tool → JSON-RPC error `-32602`. Malformed JSON → `-32700` with `id: null`.

## Design
```rust
struct ToolDef { name: &'static str, description: &'static str, schema: fn() -> Value, call: Route }
enum Route { Get(&'static str), Post(&'static str), Patch(&'static str), Put(&'static str) }
```
Path templates use `{id}` / `{worker_id}` placeholders filled from arguments; remaining arguments become the
JSON body (POST/PATCH/PUT) or query string (GET). Keep the protocol handling (`handle_message(&Value) -> Option<Value>`)
separate from I/O so it is unit-testable, and the HTTP calls behind a small `ApiClient` struct using `reqwest`.

## Tools (v0.1)
| Tool | Route |
|---|---|
| `whoami` | GET /me |
| `list_legal_employers`, `create_legal_employer`, `update_legal_employer` | /legal-employers |
| `list_work_locations`, `create_work_location` | /work-locations |
| `list_job_roles`, `create_job_role`, `update_job_role` | /job-roles (WP-101) |
| `list_departments`, `create_department` | /departments (WP-102) |
| `list_workers` (filters: status, worker_type, location_id, q), `get_worker`, `create_worker`, `update_worker_profile` | /workers (WP-103) |
| `list_custom_fields` | /custom-fields (WP-105) |
| `get_audit_log` (entity_type, entity_id, limit) | GET /audit |

Do **not** expose sensitive-data endpoints (`/workers/{id}/sensitive`) over MCP in v0.1.
Descriptions should say what the tool does and what each argument means; see the WP-101/102/103/105 specs for
field names. Write schemas by hand with `serde_json::json!`.

## Tests (minimum)
- Unit: `initialize`, `tools/list` (every tool has a non-empty description and an object schema), `ping`, notification gets no reply, unknown method -32601, malformed line -32700.
- Integration (tokio test): start the real API in-process (`hrms_api::router` + `hrms_store::Store::memory()` +
  `hrms_store::users::init_organization`) on `127.0.0.1:0`, then call `tools/call` for `whoami`, `create_legal_employer`
  (success) and `create_legal_employer` with an invalid body (`isError: true`, contains the field name).

## Done when
`cargo test --workspace` and `cargo clippy --workspace -- -D warnings` pass, and only files under `crates/mcp/` changed.
Add a short "Connect Claude" section to `crates/mcp/README.md` showing a Claude Code / Claude Desktop MCP config entry
that runs `hrms mcp --token <agent token>`.
