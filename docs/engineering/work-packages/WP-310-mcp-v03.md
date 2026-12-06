# WP-310: MCP tools for v0.3 (scheduling, time, webhooks-free)

Read `crates/mcp/README.md`, `crates/mcp/src/tools.rs`, `crates/mcp/tests/integration.rs` and the API sections of
WP-301, 302, 303, 305, 306, 308. Follow the existing tool pattern exactly (schema, call, one integration test per tool
group against the real API).

## Files you own
- `crates/mcp/src/tools.rs`, `crates/mcp/tests/integration.rs`, `crates/mcp/README.md`

## Tools (name → API call)
| Tool | Call |
|---|---|
| `list_pay_periods` | `GET /pay-schedules` then `GET /pay-schedules/{id}/periods?from&to` (input: schedule_id, from, to) |
| `list_events` / `get_event` / `create_event` / `update_event` | `GET /events?from&to` / `GET /events/{id}` / `POST /events` / `PATCH /events/{id}` |
| `list_shifts` / `create_shift` / `update_shift` | `GET /shifts?from&to&event_id&worker_id` / `POST /shifts` / `PATCH /shifts/{id}` |
| `publish_shifts` | `POST /shifts/publish` |
| `assign_shift` / `unassign_shift` | `POST /shifts/{id}/assign` / `/unassign` (description: "returns conflicts as warnings or 409 when blocked") |
| `offer_shift` | `POST /shifts/{id}/offer` |
| `list_shift_requests` | `GET /shift-requests?status` |
| `list_time_entries` | `GET /time-entries?worker_id&from&to` |
| `create_time_entry` | `POST /time-entries` (description: "for a missed punch; needs a reason") |
| `list_timesheets` / `approve_timesheet` | `GET /timesheets?period_id&status` / `POST /timesheets/{id}/approve` |
| `list_work_logs` / `approve_work_log` | `GET /work-logs?status&worker_id` / `POST /work-logs/{id}/approve` |

No tools for clocking in/out as someone else, voiding time entries, or webhooks.

## Done when
`cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings` pass; README lists the new tools.
