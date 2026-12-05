# WP-101 Job roles

**Milestone:** v0.1 · **PRD:** §6.3 ROL-1, ROL-2, ROL-6 · **Depends on:** WP-000 · **Agent:** builder (haiku)

Job roles describe kinds of work ("Second Shooter", "Cashier"). They are org setup
data used later by agreements, shifts and time entries. Not to be confused with
access roles (`hrms_core::auth::AccessRole`).

## Files you own
- `crates/core/src/roles.rs`
- `crates/store/migrations/0003_roles.sql`
- `crates/store/src/roles.rs`
- `crates/api/src/routes/roles.rs`

## Domain (`hrms_core::roles`)

```rust
pub enum PayBasis { Hourly, PerEvent, PerShift, Daily, Salary, ProjectFee }      // snake_case
pub enum WorkerEligibility { Employees, Contractors, Both }                        // snake_case
pub enum Eeo1Category {                                                            // snake_case
    ExecutiveSeniorOfficials, FirstMidOfficials, Professionals, Technicians, SalesWorkers,
    AdministrativeSupport, CraftWorkers, Operatives, LaborersHelpers, ServiceWorkers,
}

pub struct JobRole {
    pub id: Uuid, pub organization_id: Uuid,
    pub name: String,                       // required, ≤100 chars, unique per org (case-insensitive)
    pub description: Option<String>,        // ≤2000
    pub default_pay_basis: PayBasis,
    pub default_rate: Option<Cents>,        // ≥ 0 when present. Suggestion only.
    pub eligibility: WorkerEligibility,
    pub workers_comp_code: Option<String>,  // ≤10, digits only (e.g. "8810")
    pub eeo1_category: Option<Eeo1Category>,
    pub flsa_exempt_eligible: bool,         // default false
    pub active: bool,
    pub created_at, pub updated_at: DateTime<Utc>,
}
pub struct NewJobRole { name, description, default_pay_basis, default_rate, eligibility, workers_comp_code, eeo1_category, flsa_exempt_eligible: Option<bool> /* default false */ }
pub struct UpdateJobRole { every field Option<…>; nullable fields Option<Option<…>>; active: Option<bool> }
pub fn validate_new_job_role(&NewJobRole) -> Result<()>;
pub fn validate_update_job_role(&UpdateJobRole) -> Result<()>;
```
Extra rule: `flsa_exempt_eligible = true` is only allowed with `default_pay_basis = salary`
(field error on `flsa_exempt_eligible`: "exempt roles must be salaried").

## Storage
Table `job_roles` following `0002_organization.sql` conventions. Money column `default_rate_cents INTEGER`.
`UNIQUE (organization_id, name COLLATE NOCASE)`. Map unique violations to `Error::Conflict` (already done by `db_err`).

Service fns (permissions: read = `OrgRead`, write = `OrgWrite`; entity type `"job_role"` in audit):
`create_job_role`, `get_job_role`, `list_job_roles(store, actor, include_inactive: bool)`, `update_job_role`.

## API
- `GET /job-roles?include_inactive=true|false` (default false)
- `POST /job-roles` → 201
- `GET /job-roles/{id}`, `PATCH /job-roles/{id}`

## Tests (minimum)
- core: valid role passes; empty name; negative rate; non-digit comp code; exempt + hourly rejected.
- store: CRUD + audit entries; duplicate name differing only in case → Conflict; Manager cannot create; other org invisible; list hides inactive by default.
- api: create → 201, duplicate → 409, invalid → 422 with field names, list.

## Done when
`cargo test --workspace` and `cargo clippy --workspace -- -D warnings` pass, and only the files above changed.
