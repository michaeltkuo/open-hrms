# Open HRMS

A generic, open-source HR system for teams that mix W-2 employees and 1099
contractors: offers and onboarding, flexible pay agreements, time tracking, a
self-service shift board, payroll export, feedback and year-end tax documents.
Agent-ready through a built-in MCP server.

Status: v0.1 foundation built (people, org setup, personnel actions, audit log, MCP server, web UI). Start with the [product requirements document](docs/PRD.md) and the [HR coverage review](docs/HR-COVERAGE.md).

License: MIT

## Try it

```bash
cargo build -p hrms-server
(cd apps/web && pnpm install && pnpm build)
./target/debug/hrms init --org "My Company" --email you@example.com --name "Your Name" --password "choose-a-long-one"
./target/debug/hrms serve        # open http://127.0.0.1:7400 and sign in
```

Connect an AI agent (Claude) over MCP: see [crates/mcp/README.md](crates/mcp/README.md).
How the code is organized and how agents build it: [docs/engineering](docs/engineering/README.md).
