# hrms-mcp

An MCP server (stdio) that lets AI agents use Open HRMS. Each tool calls the HTTP API
with the token the server was started with, so every action has that user's permissions
and is audited.

## Connect Claude

1. Create an agent token. It is shown once, so copy it:

   ```bash
   curl -s -X POST http://127.0.0.1:7400/api/v1/tokens \
     -H "authorization: Bearer <owner token>" -H "content-type: application/json" \
     -d '{"name": "Claude", "actor_type": "agent"}'
   ```

2. Add the server to your MCP config. In Claude Code, put this in `.mcp.json` at the
   project root. In Claude Desktop, put it in `claude_desktop_config.json`:

   ```json
   {
     "mcpServers": {
       "open-hrms": {
         "command": "hrms",
         "args": ["mcp", "--token", "<agent token>", "--api-url", "http://127.0.0.1:7400"]
       }
     }
   }
   ```

   `hrms` must be on your PATH, or use its full path. The server must be running
   (`hrms serve`) at the `--api-url`.

To keep the token out of the process list, leave `--token` out and set `HRMS_TOKEN` in
the server's `env` block instead. `HRMS_API_URL` works the same way for `--api-url`.

## Tools

Each tool maps to one HTTP route. Dates are `YYYY-MM-DD`; times are RFC 3339 with a time zone.
Calls that the API refuses come back as tool errors with the reason.

| Area | Tools |
|---|---|
| Organization (v0.1) | `whoami`, `list_legal_employers`, `create_legal_employer`, `update_legal_employer`, `list_work_locations`, `create_work_location`, `list_job_roles`, `create_job_role`, `update_job_role`, `list_departments`, `create_department` |
| People (v0.1) | `list_workers`, `get_worker`, `create_worker`, `update_worker_profile`, `list_custom_fields`, `get_audit_log` |
| Pay periods (v0.3) | `list_pay_periods` |
| Events and shifts (v0.3) | `list_events`, `get_event`, `create_event`, `update_event`, `list_shifts`, `create_shift`, `update_shift`, `publish_shifts`, `assign_shift`, `unassign_shift`, `offer_shift`, `list_shift_requests` |
| Time (v0.3) | `list_time_entries`, `create_time_entry` (missed punches only; a reason is required) |
| Timesheets (v0.3) | `list_timesheets`, `approve_timesheet` |
| Work logs (v0.3) | `list_work_logs`, `approve_work_log` |
| Rules and notifications (v0.2) | `get_minimum_wage`, `get_onboarding_requirements`, `list_notifications` |
| Pay agreements (v0.2) | `list_agreements`, `create_agreement` (returns warnings; they never block saving), `check_pay_terms` |
| Offers and templates (v0.2) | `list_templates`, `list_offers`, `get_offer`, `create_offer`, `update_offer`, `send_offer` |
| Onboarding and policies (v0.2) | `list_onboarding`, `get_onboarding`, `add_onboarding_task`, `list_policies`, `create_policy`, `list_documents` (metadata only) |
| Pending actions and personnel (v0.2) | `list_pending_actions`, `request_personnel_action`, `list_personnel_actions`, `approve_personnel_action` |
| Time off (v0.4) | `list_time_off_types`, `list_holidays`, `get_time_off_balances`, `list_time_off_requests`, `create_time_off_request`, `approve_time_off_request`, `deny_time_off_request` (a note is required), `time_off_calendar` |
| Pay (v0.4) | `list_pay_schedules`, `list_pay_runs`, `get_pay_run`, `create_pay_run`, `build_pay_run`, `list_pay_inputs`, `create_pay_input`, `list_contractor_payments`, `record_contractor_payment` |
| Year-end (v0.4) | `year_end_summary` |

An agent's `send_offer` and `approve_personnel_action` do not take effect at once. The
API queues them as a pending action (status `pending`) for a person to approve, and the
tool returns that pending action.

Not exposed: clocking in or out for someone else, voiding time entries, locking or exporting
pay runs, the 1099-NEC CSV (it contains TINs), voiding contractor payments, webhooks, worker
imports, document content, users, tokens, invites, and approving pending actions.
`list_pay_periods` takes a pay schedule id from `list_pay_schedules`.

Logs go to stderr. Stdout carries only protocol messages.
