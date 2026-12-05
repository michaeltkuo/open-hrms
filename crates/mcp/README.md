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

Logs go to stderr. Stdout carries only protocol messages.
