# Versioning and releases

## One version for the whole product

Open HRMS has a single version number, shared by every Rust crate
(`[workspace.package] version` in `Cargo.toml`) and the web app
(`apps/web/package.json`). `scripts/check-version.sh` fails if they disagree or
if `CHANGELOG.md` has no section for the current version.

The running version is visible in three places: `hrms --version`,
`GET /api/v1/version` (no sign-in needed), and the bottom of the web UI's sidebar.
MCP clients see it in `serverInfo.version`.

## Semantic Versioning: what each number means

`MAJOR.MINOR.PATCH`, following [semver.org](https://semver.org).

**Before 1.0 (now):** the product is a proof of concept, so:
- **MINOR** (`0.1 → 0.2`): a milestone from the PRD roadmap (v0.2 Offers & onboarding, …), or any breaking change.
- **PATCH** (`0.1.0 → 0.1.1`): fixes and small additions that don't break anything.

**From 1.0:** standard semver:
- **MAJOR**: a breaking change (see below).
- **MINOR**: new features that don't break anything.
- **PATCH**: bug fixes only.

### What counts as breaking

The product has four public surfaces. A change is breaking if it can break an
existing user of any of them:

| Surface | Breaking examples | Not breaking |
|---|---|---|
| **HTTP API** (`/api/v1`) | removing or renaming a route or field, changing a field's type or meaning, a new required input | new routes, new optional inputs, new response fields |
| **MCP tools** | removing or renaming a tool or argument, changing what a tool does | new tools, new optional arguments |
| **Database** | a migration that loses data or needs manual steps | additive migrations (they run automatically on start) |
| **CLI** (`hrms …`) | removing or renaming a command or flag | new commands or flags |

A breaking API change also needs a new API path version (`/api/v2`) once the
project is past 1.0.

## Recording changes

- Every merged work package adds a line under `## [Unreleased]` in `CHANGELOG.md`,
  in the right group (Added, Changed, Deprecated, Removed, Fixed, Security), naming the WP.
- In the agent factory, the **orchestrator** writes these lines when it merges a
  builder's work. Builders don't edit the changelog, because parallel builders
  would all conflict on that one file.
- Write entries for people who use the product, not for developers: what changed for them.

## The pipeline (GitHub Actions)

```
feature branch ──PR──▶ CI (.github/workflows/ci.yml) ──merge──▶ main ──▶ Release (.github/workflows/release.yml)
                       format · lint · tests ·                          new version? ─ no ─▶ stop
                       min Rust version · web build ·                        │ yes
                       version check · changelog ·                           ▼
                       dependency audit                     test + build Linux/macOS/Windows
                                                                             ▼
                                                          tag vX.Y.Z · GitHub release with
                                                          CHANGELOG section as notes + checksums
```

- **CI** runs on every pull request and every push to `main`. A PR must add a changelog
  line unless it carries the `skip-changelog` label (Dependabot PRs get it automatically).
- **Release** runs on every push to `main`, but only does something when the version in
  `Cargo.toml` has no tag yet. **Changing the version number in a PR is what ships a release.**
  Merges that don't change the version just accumulate under `## [Unreleased]`.
- Versions `0.x` and pre-releases (`1.0.0-beta.1`) are published as GitHub pre-releases.
- Release assets: `open-hrms-vX.Y.Z-<platform>.tar.gz|zip` containing the `hrms` binary,
  the built web UI (`web/`), README, CHANGELOG and LICENSE, plus `SHA256SUMS.txt`.

## Cutting a release

1. Open a PR (often called a release PR) that:
   - sets the new version in `Cargo.toml` (`[workspace.package] version`) and `apps/web/package.json`;
   - renames `## [Unreleased]` in `CHANGELOG.md` to `## [X.Y.Z] - YYYY-MM-DD`, adds a fresh empty
     `## [Unreleased]` above it, and updates the comparison links at the bottom.
2. CI checks that everything agrees (`scripts/check-version.sh`).
3. Merge it. The Release workflow tags `vX.Y.Z` on `main` and publishes the release.

Never create release tags by hand; the workflow is the only thing that tags, so every tag
points at merged, tested code. To retry a failed release, fix the cause and re-run the
workflow from the Actions tab (it is also manually triggerable).

## Recommended repository settings (one-time, in GitHub)

- **Branch protection on `main`** (Settings → Branches): require a pull request, and require
  the CI checks `Rust (format, lint, test)`, `Rust minimum version (1.94)`, `Web UI (typecheck, build)`
  and `Version and changelog` to pass.
- **Labels:** create `skip-changelog` and `dependencies`.
- **Actions permissions** (Settings → Actions → General): allow GitHub Actions to create releases
  (`Read and write permissions` for the workflow token).

## Other version numbers

- **Database schema:** the numbered files in `crates/store/migrations/` are the schema history.
  `GET /api/v1/version` reports the latest applied migration.
- **Documents:** the PRD keeps its own draft number (v0.3) and change log at its top;
  it describes plans, not the shipped product.
