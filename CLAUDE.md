# Open HRMS

Open-source HR system. Rust core (`crates/`), React + TypeScript UI (`apps/web`).

- Product: `docs/PRD.md`, `docs/HR-COVERAGE.md`
- Engineering rules and layout: `docs/engineering/README.md` (read before changing code)
- Work queue: `docs/engineering/BACKLOG.md`; specs in `docs/engineering/work-packages/`
- Agent workflow: `docs/engineering/FACTORY.md`

Gate before committing: `cargo test --workspace && cargo clippy --workspace -- -D warnings`, and `pnpm build` in `apps/web` for UI changes.
