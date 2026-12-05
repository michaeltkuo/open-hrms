# Open HRMS

Open-source HR system. Rust core (`crates/`), React + TypeScript UI (`apps/web`).

- Product: `docs/PRD.md`, `docs/HR-COVERAGE.md`
- Engineering rules and layout: `docs/engineering/README.md` (read before changing code)
- Work queue: `docs/engineering/BACKLOG.md`; specs in `docs/engineering/work-packages/`
- Agent workflow: `docs/engineering/FACTORY.md`

Versioning: one product version (semver) in `Cargo.toml` + `apps/web/package.json`; record changes under `## [Unreleased]` in `CHANGELOG.md`. Rules: `docs/engineering/RELEASING.md`.

Gate before committing: `cargo test --workspace && cargo clippy --workspace -- -D warnings`, `pnpm build` in `apps/web` for UI changes, and `scripts/check-version.sh`.
