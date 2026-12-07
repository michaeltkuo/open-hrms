# WP-409: MCP tools for v0.4 (time off, pay)

Same pattern as WP-310. Read the API sections of WP-401, 402, 404, 405, 406, 407, 408.

## Files you own
- `crates/mcp/src/tools.rs`, `crates/mcp/tests/integration.rs`, `crates/mcp/README.md`

## Tools
| Tool | Call |
|---|---|
| `list_time_off_types` / `list_holidays` | `GET /time-off/types` / `GET /holidays?year` |
| `get_time_off_balances` | `GET /workers/{id}/time-off/balances?on` |
| `list_time_off_requests` / `create_time_off_request` | `GET /time-off/requests?status&worker_id` / `POST /time-off/requests` |
| `approve_time_off_request` / `deny_time_off_request` | `POST /time-off/requests/{id}/approve` / `/deny` |
| `time_off_calendar` | `GET /time-off/calendar?from&to` |
| `list_pay_runs` / `get_pay_run` | `GET /pay-runs` / `GET /pay-runs/{id}` |
| `create_pay_run` / `build_pay_run` | `POST /pay-runs` / `POST /pay-runs/{id}/build` |
| `list_pay_inputs` / `create_pay_input` | `GET /pay-inputs?status&worker_id` / `POST /pay-inputs` |
| `list_contractor_payments` / `record_contractor_payment` | `GET /contractor-payments` / `POST /contractor-payments` |
| `year_end_summary` | `GET /year-end/{year}?legal_employer_id` |

No tools for locking pay runs, exporting files, the 1099 CSV (contains TINs), or voiding payments.

## Done when
`cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings` pass; README lists the new tools.
