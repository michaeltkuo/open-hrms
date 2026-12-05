# WP-102 Departments

**Milestone:** v0.1 · **PRD:** §6.1 ORG-3 · **Depends on:** WP-000 · **Agent:** builder (haiku)

Hierarchical teams (a department may have a parent department).

## Files you own
- `crates/core/src/departments.rs`
- `crates/store/migrations/0004_departments.sql`
- `crates/store/src/departments.rs`
- `crates/api/src/routes/departments.rs`

## Domain (`hrms_core::departments`)
```rust
pub struct Department {
    pub id: Uuid, pub organization_id: Uuid,
    pub name: String,               // required, ≤100, unique per org among siblings (same parent), case-insensitive
    pub code: Option<String>,       // ≤20, letters/digits/-/_ only, unique per org when present
    pub parent_id: Option<Uuid>,
    pub active: bool,
    pub created_at, pub updated_at: DateTime<Utc>,
}
pub struct NewDepartment { name, code, parent_id }
pub struct UpdateDepartment { name: Option<String>, code: Option<Option<String>>, parent_id: Option<Option<Uuid>>, active: Option<bool> }
```
Pure fn in core, unit-tested: `pub fn would_create_cycle(id: Uuid, new_parent: Uuid, parent_of: impl Fn(Uuid) -> Option<Uuid>) -> bool`
(walk up from `new_parent`; true if it reaches `id`; also true if `new_parent == id`).

## Storage
Table `departments`. `parent_id BLOB REFERENCES departments(id)`. Sibling-name uniqueness is enforced in the
service (SQLite UNIQUE treats NULL parents as distinct), returning `Error::Conflict`.
`code` uniqueness: partial unique index `WHERE code IS NOT NULL`.

Service fns (read `OrgRead`, write `OrgWrite`, audit entity `"department"`):
`create_department`, `get_department`, `list_departments(include_inactive)`, `update_department`.
- Parent must exist in the same org (`Error::Validation` on `parent_id`).
- Updating `parent_id` must not create a cycle (`Error::Validation` on `parent_id`: "would create a cycle").
- Deactivating a department that has active children → `Error::Conflict`.

## API
`GET /departments?include_inactive=`, `POST /departments`, `GET /departments/{id}`, `PATCH /departments/{id}`.

## Tests (minimum)
core: cycle detection (self, direct, deep, none). store: CRUD + audit, sibling duplicate → Conflict, same name under
different parents OK, cycle rejected, deactivate parent with active child → Conflict, other-org parent rejected,
Manager cannot write. api: 201/409/422 paths.

## Done when
`cargo test --workspace` and `cargo clippy --workspace -- -D warnings` pass, and only the files above changed.
