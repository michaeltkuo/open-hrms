# WP-114b: Error shape, uniqueness, pagination (api + store)

Findings F12 (uniqueness), F14, F16 (pagination) in `../findings/2026-12-v0.1-trial.md`.
Runs after WP-113 is merged, beside WP-114a and WP-115.

## Files you own
- `crates/api/src/extract.rs`, `crates/api/src/error.rs`
- the v0.1 route files only: `crates/api/src/routes/{auth,audit,custom_fields,departments,organization,personnel_actions,roles,system,workers}.rs` (handlers + tests). Other route files belong to v0.2+ work packages running in parallel; they switch to the new extractors themselves.
- `crates/store/src/db.rs`: `db_err` only
- `crates/store/src/{organization,roles,departments,custom_fields,workers,personnel_actions,audit,users}.rs`:
  only the list functions (pagination), the uniqueness checks below, and `create_token`'s name check
- `apps/web/src/lib/api.ts`: nothing unless a response shape changes (it should not)

## 1. One error shape (F14)
In `extract.rs` add `Path<T>` and `Query<T>` wrappers like the existing `Json<T>`: on rejection return
`ApiError(Error::Validation(vec![FieldError::new("_path" | "_query", <rejection body text>)]))` (422).
Switch every route to `crate::extract::{Path, Query}`.
`db_err`: a unique violation becomes `Error::Conflict("already exists".into())`; never put the SQLite message
in an error. Store fns that want a clearer message check first (below).

## 2. Uniqueness that ignores case, Unicode included (F12)
Names compared with Rust `to_lowercase()` (not SQL `lower()`, which is ASCII-only). Before insert/rename, load
the names in the same scope inside the write transaction and compare:
- job role name, department name (per parent, as today), department `code` (org-wide), custom field key,
  legal employer name, work location name (per employer). Conflict message: `"<field> already in use"`.
- Legal employer: the same EIN on two active employers → Conflict `"ein already in use"`.

## 3. Pagination (F16)
`GET /workers`, `GET /personnel-actions`, `GET /audit` accept `limit` (1..=1000, default 1000 for workers and
actions, 200 for audit) and `offset` (≥ 0, default 0). Out-of-range → 422 on `limit`/`offset` (no clamping).
Response body stays a JSON array; add header `X-Total-Count` with the total before paging.
Store list fns take a `Page { limit: i64, offset: i64 }` (define it in `crates/store/src/db.rs`, derive
`Debug, Clone, Copy`) and return `(Vec<T>, i64)`.

## 4. Token names
`create_token`: name trimmed, 1..=100 chars, no control characters → else Validation on `name`.

## Tests (minimum)
- `GET /workers/not-a-uuid` → 422 JSON with code `validation`; `GET /workers?limit=-5` → 422; `?limit=2` returns 2
  and `X-Total-Count`.
- creating `Ünïcode` then `üNÏCODE` job role → 409 with message `name already in use` and no `UNIQUE` in the body.
- department code `ab` vs `AB` → 409. Two employers same EIN → 409.
- token name `""` and a 101-char name → 422.

## Done when
`cargo test --workspace && cargo clippy --workspace -- -D warnings` and `cd apps/web && pnpm build` pass.
