# WP-213: MCP tools for v0.2

Read `crates/mcp/README.md`, `crates/mcp/src/tools.rs` and `crates/mcp/tests/integration.rs` first: tools call the
HTTP API with the agent token; each tool has a JSON schema and a test against the real API.

## Files you own
- `crates/mcp/src/tools.rs`, `crates/mcp/tests/integration.rs`, `crates/mcp/README.md`

## Tools to add (name → API call)
| Tool | Call |
|---|---|
| `get_minimum_wage` | `GET /rules/minimum-wage?state&date` |
| `get_onboarding_requirements` | `GET /rules/onboarding?worker_type&state&employee_count` |
| `list_notifications` | `GET /notifications?unread` |
| `list_agreements` | `GET /workers/{worker_id}/agreements` |
| `create_agreement` | `POST /workers/{worker_id}/agreements` (returns warnings; say so in the description) |
| `check_pay_terms` | `POST /agreements/check` |
| `list_templates` | `GET /templates?kind` |
| `list_offers` / `get_offer` | `GET /offers?status` / `GET /offers/{id}` |
| `create_offer` / `update_offer` | `POST /offers` / `PATCH /offers/{id}` |
| `send_offer` | `POST /offers/{id}/send` (description: "An agent's send waits for a person to approve it; the result is a pending action.") |
| `list_onboarding` / `get_onboarding` | `GET /onboarding` / `GET /workers/{worker_id}/onboarding` |
| `add_onboarding_task` | `POST /onboarding/{checklist_id}/tasks` |
| `list_policies` / `create_policy` | `GET /policies` / `POST /policies` |
| `list_documents` | `GET /documents?worker_id&category` (metadata only; no content tool) |
| `list_pending_actions` | `GET /pending-actions?status` |
| `request_personnel_action` / `list_personnel_actions` / `approve_personnel_action` | `POST /personnel-actions` / `GET /personnel-actions` / `POST /personnel-actions/{id}/approve` (agent approval returns a pending action) |
| `import_workers_dry_run` | `POST /imports/workers` with `dry_run: true` forced (no real-import tool) |

No tools for sensitive data, documents content, users, tokens, invites, or approving pending actions.
A 202 response is a success: return its JSON with a leading line "Pending human approval:".

## Tests
Extend the "every tool works against the real API" integration test: each new tool called once with an agent token
against a `TestApp` (seed what it needs through the API as the owner user). `send_offer` and
`approve_personnel_action` must return the pending text.

## Done when
`cargo test --workspace && cargo clippy --workspace -- -D warnings` pass.
