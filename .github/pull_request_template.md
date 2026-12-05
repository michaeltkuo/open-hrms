## What changed

<!-- One or two sentences, for someone who uses the product. -->

## Work package

<!-- e.g. WP-201, or "none" -->

## Checklist

- [ ] `cargo test --workspace` and `cargo clippy --workspace --all-targets -- -D warnings` pass
- [ ] `pnpm build` passes in `apps/web` (if UI changed)
- [ ] Line added under `## [Unreleased]` in `CHANGELOG.md` (or PR labelled `skip-changelog`)
- [ ] Breaking change? If so, it's called out above (see `docs/engineering/RELEASING.md`)
- [ ] Releasing? Version bumped in `Cargo.toml` and `apps/web/package.json`, changelog section dated
