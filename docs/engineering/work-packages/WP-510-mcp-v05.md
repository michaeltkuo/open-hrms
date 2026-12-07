# WP-510: MCP tools for v0.5 (people management, reports)

Same pattern as WP-310. Read the API sections of WP-501, 502, 504, 505, 506, 507, 508.

## Files you own
- `crates/mcp/src/tools.rs`, `crates/mcp/tests/integration.rs`, `crates/mcp/README.md`

## Tools
| Tool | Call |
|---|---|
| `list_goals` / `create_goal` / `add_goal_check_in` | `GET/POST /workers/{id}/goals` / `POST /goals/{id}/check-ins` |
| `list_one_on_ones` / `create_one_on_one` | `GET/POST /workers/{id}/one-on-ones` |
| `add_feedback_note` | `POST /workers/{id}/feedback` |
| `list_training_items` / `assign_training` / `training_standing` / `expiring_certifications` | `GET /training-items` / `POST /training-assignments` / `GET /workers/{id}/training-standing` / `GET /training/expiring` |
| `start_offboarding` / `get_offboarding` / `list_open_offboarding` | `POST /workers/{id}/offboarding` / `GET /workers/{id}/offboarding` / `GET /offboarding?status=open` |
| `run_report` | `GET /reports/{name}` (enum of report names; JSON only) |
| `compliance_items` | `GET /compliance` |
| `list_terms` | `GET /terms` |

No tools for HR cases (human only), corrective actions, feedback reads of confidential notes, or the audit export.

## Done when
`cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings` pass; README lists the new tools.
