# Engineering Guide

How the code is organized and the rules every change follows. Agents read this
before any work package.

## Layout

```
crates/core     hrms-core   Domain types, validation, permissions. No I/O, no sqlx.
crates/store    hrms-store  SQLite persistence + application services (permission
                            check → validate → transaction → audit → commit).
crates/api      hrms-api    Axum HTTP API under /api/v1. Thin handlers.
crates/mcp      hrms-mcp    MCP server (stdio) that calls the HTTP API with a token.
crates/server   hrms        The binary: `hrms init | serve | mcp`.
apps/web                    React + TypeScript UI (Vite), served by `hrms serve`.
docs/engineering/work-packages/   One spec per unit of work.
```

## Commands

```bash
cargo test --workspace                 # all Rust tests
cargo test -p hrms-store roles         # one module's tests
cargo clippy --workspace -- -D warnings
cd apps/web && pnpm install && pnpm build
cargo run -p hrms-server -- init --org "Demo" --email you@example.com --name You --password "at-least-10"
cargo run -p hrms-server -- serve      # http://127.0.0.1:7400 (UI if apps/web/dist exists)
```

## The reference slice

`organization` (legal employers + work locations) is implemented end to end and is
the pattern to copy. Read these four files before writing a new domain area:

1. `crates/core/src/organization.rs`: entity, `New*`, `Update*`, `validate_*`, tests
2. `crates/store/migrations/0002_organization.sql`: table conventions
3. `crates/store/src/organization.rs`: Row struct, `From<Row>`, create/get/list/update, tests
4. `crates/api/src/routes/organization.rs`: routes and HTTP tests
5. `apps/web/src/pages/EmployersPage.tsx`: list + create page

## Rules

**Data**
- IDs: UUID v7 from `hrms_core::ids::new_id()`, stored as `BLOB`.
- Every table has `organization_id BLOB NOT NULL`; every query filters by `actor.organization_id`.
- Timestamps: `chrono::DateTime<Utc>`, columns `TEXT`. Dates without time: `chrono::NaiveDate`, `TEXT`.
- Money: `hrms_core::money::Cents` (i64), column `INTEGER`, name ends in `_cents`. Never floats.
- Enums: `#[serde(rename_all = "snake_case")]`, stored as `TEXT` with a `CHECK (col IN (...))`.
  Give each enum `as_str()` and `parse()` like `AccessRole`.
- Free-form JSON (custom field values): `TEXT` column holding a JSON object.
- No hard deletes of HR records. Use `active` or a status.
- Migrations: one new file per work package, numbered as the spec says. Never edit a
  migration that is already merged.
- SQL built with `format!` must be wrapped in `sqlx::AssertSqlSafe(...)`. Only
  interpolate constants (column lists), never user input. Bind every value with `?`.

**Services (hrms-store)**
- Every public fn takes `(&Store, &Actor, ...)` and starts with `actor.require(Permission::X)?`
  (or a documented self-service rule using `actor.is_self(worker_id)`).
- Validate with the `hrms_core` validator before touching the database.
- Writes happen in one transaction that also calls `audit::record(...)`.
- Cross-entity references are checked to exist in the same organization; report a
  missing one as `Error::Validation` on that field.
- Sensitive values (SSN/TIN, DOB, bank) are encrypted with `store.crypto` and never
  written to the audit log in plaintext.

**API (hrms-api)**
- Paths are kebab-case plurals: `GET/POST /things`, `GET/PATCH /things/{id}`.
  Actions are `POST /things/{id}/<verb>`.
- Create returns 201. Errors use the shape in `crates/api/src/error.rs`.
- Use `crate::extract::Json` (not `axum::Json`) for request bodies.
- Every route gets an HTTP test using `crate::testing::TestApp`.

**Permissions**
- New permissions are added to `hrms_core::auth::Permission` and `granted_to()`.
  Only the work package that says so may add one.

**Tests**
- Each service fn: happy path, validation failure, permission denied, other-org invisible.
- Pure rules (validation, pay math) get table-driven unit tests in `hrms-core`.

**Style**
- `cargo fmt`; no `unwrap()` outside tests; doc comment on every public item that isn't obvious.
- No new crates without the spec allowing them.

## UI conventions (apps/web)

The design system is `apps/web/src/styles.css` (tokens and component classes) plus the
components in `apps/web/src/components/ui.tsx`. Use them; don't write one-off CSS or inline
`style={{…}}`, and never hard-code a color: use a token (`var(--text-2)`, `var(--danger)`, …)
so light and dark mode both work. Rebranding means changing the `--accent-*` tokens only.

Page shape:

- **List pages**: `PageHeader` (title, one-line `description`, primary `Button` with an
  icon in `action`) → `FilterBar` (`SearchInput` first, then `Field`s with selects) →
  `Table`. Create/edit forms live in a `Drawer` opened by the header button or a row's
  Edit link, not inline under the table. Reference: `EmployersPage.tsx`, `WorkersPage.tsx`.
- **Detail pages**: `PageHeader` with `back`, a summary `Section` (`DescriptionList
  layout="grid"`, `StatusBadge`), then `Tabs` instead of a long stack of cards.
- **Statuses** render as `<StatusBadge status={x.status} />` (tone comes from
  `statusTone`); labels use `humanize()`. Badges always carry text, never color alone.
- **Messages**: `Alert` (`tone` success / warning / danger / info) and `ErrorBanner`.
  Empty lists use `EmptyState` (the `Table` `empty` prop does this for you).
- **Buttons**: a bare `<button>` is primary. Use `Button variant="secondary" | "ghost" |
  "danger"`, `className="link"` for inline text actions, and at most one primary button
  per form or header. Group form buttons in `<div className="form-actions">`.
- **Copy**: one short sentence of help text at most. Prefer a clear label over a paragraph.
- Icons come from `lucide-react` at 16px (14px in small buttons).
- Sidebar entries go into the right group in `components/Layout.tsx` `NAV`.

## Work packages

See [BACKLOG.md](BACKLOG.md). Each spec lists the exact files it owns. A work package
never edits files outside its list; if it must, it stops and reports why.
