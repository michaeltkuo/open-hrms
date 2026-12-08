# Open HRMS

A generic, open-source HR system for teams that mix W-2 employees and 1099
contractors: offers and onboarding, flexible pay agreements, time tracking, a
self-service shift board, payroll export, feedback and year-end tax documents.
Agent-ready through a built-in MCP server.

Status: v0.1 foundation built (people, org setup, personnel actions, audit log, MCP server, web UI). Start with the [product requirements document](docs/PRD.md) and the [HR coverage review](docs/HR-COVERAGE.md).

License: MIT

## Try it

### Prerequisites (macOS)

You need three tools. Each is a one-time install.

1. **Rust** (1.94 or newer), via Homebrew's rustup:
   ```bash
   brew install rustup
   rustup default stable
   ```
   Homebrew installs rustup as "keg-only", so add it to your PATH. Add this line to `~/.zshrc`, then open a new terminal:
   ```bash
   export PATH="/opt/homebrew/opt/rustup/bin:$HOME/.cargo/bin:$PATH"
   ```
   Check with `cargo --version`.
2. **Node.js 22 or newer**: `brew install node`. Check with `node --version`.
3. **pnpm 10**, the web UI's package manager: `npm install -g pnpm@10.28.0`. Check with `pnpm --version`.

On Linux or Windows, install the same three tools with their usual installers (rustup.rs, nodejs.org, pnpm.io).

### Build and run

Run these from the repository root.

```bash
cargo build -p hrms-server                          # builds ./target/debug/hrms
(cd apps/web && pnpm install && pnpm build)         # builds the web UI into apps/web/dist
./target/debug/hrms init --org "My Company" --email you@example.com --name "Your Name" --password "choose-a-long-one"
./target/debug/hrms serve                           # open http://127.0.0.1:7400 and sign in
```

- `init` creates the database in `.hrms-data/` (change it with `--data-dir`). Run it once per data directory. It prints an owner API token; you can ignore it for the web UI.
- To start over, stop the server and delete `.hrms-data/`.
- `serve` only shows the web UI if `apps/web/dist` exists, so run the `pnpm build` step first.
- `/api/v1/version` reports the running version and schema version, for example `http://127.0.0.1:7400/api/v1/version`.

### Run the tests

```bash
cargo test --workspace                              # Rust tests
cargo clippy --workspace -- -D warnings             # lint
(cd apps/web && pnpm build)                         # type-check and build the UI
```

### Work on the web UI

Run `pnpm dev` in `apps/web` in a second terminal while `hrms serve` is running. It serves the UI with hot reload at http://localhost:5173 and sends `/api` requests to the server on port 7400.

Connect an AI agent (Claude) over MCP: see [crates/mcp/README.md](crates/mcp/README.md).
How the code is organized and how agents build it: [docs/engineering](docs/engineering/README.md).
