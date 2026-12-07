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

Not exposed: clocking in or out for someone else, voiding time entries, and webhooks.
`list_pay_periods` needs a pay schedule id, and no tool lists pay schedules yet.

Logs go to stderr. Stdout carries only protocol messages.
