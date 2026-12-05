# WP-103 Workers

**Milestone:** v0.1 · **PRD:** §6.2 PPL-1–6, PPL-11, PPL-12 · **Depends on:** WP-000 · **Agent:** builder (haiku)

The person record for W-2 employees and 1099 contractors, plus encrypted sensitive data.

## Files you own
- `crates/core/src/workers.rs`
- `crates/store/migrations/0005_workers.sql`
- `crates/store/src/workers.rs`
- `crates/api/src/routes/workers.rs`

## Domain (`hrms_core::workers`)
```rust
pub enum WorkerType { Employee, Contractor }                                   // snake_case
pub enum WorkerStatus { Candidate, Onboarding, Active, Inactive, Terminated }  // snake_case
pub enum FlsaStatus { NonExempt, Exempt }                                      // snake_case
pub enum ContractorEntity { Individual, Business }                             // snake_case
pub enum TinType { Ssn, Ein }                                                  // snake_case

pub struct Worker {
    pub id, pub organization_id: Uuid,
    // identity and contact (editable with PATCH)
    pub legal_first_name: String,            // required ≤100
    pub legal_middle_name: Option<String>,   // ≤100
    pub legal_last_name: String,             // required ≤100
    pub preferred_name: Option<String>,      // ≤100
    pub email: Option<String>,               // valid email when present (hrms_core::validate::looks_like_email), unique per org
    pub phone: Option<String>,               // ≤30
    pub address: Option<hrms_core::organization::Address>,  // validated like the reference slice when present
    pub custom_fields: serde_json::Map<String, serde_json::Value>,  // stored as JSON; validation added by WP-105 later
    // employment (set on create; changed later only through `apply_employment_change`)
    pub worker_type: WorkerType,
    pub status: WorkerStatus,
    pub legal_employer_id: Uuid,             // must exist in org
    pub home_location_id: Option<Uuid>,      // must exist in org when present
    pub department_id: Option<Uuid>,         // stored only; NOT validated in this WP (no FK)
    pub manager_id: Option<Uuid>,            // another worker in org, not self
    pub flsa_status: Option<FlsaStatus>,     // required for employees, must be None for contractors
    pub contractor_entity: Option<ContractorEntity>, // required for contractors, None for employees
    pub business_name: Option<String>,       // contractors only, ≤200
    pub start_date: Option<NaiveDate>,
    pub end_date: Option<NaiveDate>,         // ≥ start_date when both present
    pub tin_last4: Option<String>,           // derived from sensitive data; read-only
    pub created_at, pub updated_at: DateTime<Utc>,
}
impl Worker { pub fn display_name(&self) -> String /* preferred or first + " " + last */ }

pub struct NewWorker { identity/contact fields + worker_type, status (default Candidate), legal_employer_id,
                       home_location_id, department_id, manager_id, flsa_status, contractor_entity,
                       business_name, start_date, end_date }
pub struct UpdateWorkerProfile { identity/contact fields only, each Option / Option<Option> }

/// The employment fields. Used by create and by personnel actions (WP-104).
pub struct EmploymentChange { worker_type, status, legal_employer_id, home_location_id, department_id,
                              manager_id, flsa_status, contractor_entity, business_name, start_date, end_date:
                              all Option<…> (nullable ones Option<Option<…>>) }

pub struct SensitiveData {
    pub tin: Option<String>,             // SSN "123-45-6789" or EIN "12-3456789"
    pub tin_type: Option<TinType>,       // required when tin present, format must match
    pub date_of_birth: Option<NaiveDate>,// not in the future; not before 1900-01-01
    pub bank_routing: Option<String>,    // 9 digits, valid ABA checksum
    pub bank_account: Option<String>,    // 4–17 digits
}
pub fn validate_new_worker, validate_update_worker_profile, validate_employment(&Worker) /* whole-record rules */, validate_sensitive
pub fn aba_checksum_ok(&str) -> bool   // 3*(d1+d4+d7) + 7*(d2+d5+d8) + (d3+d6+d9) ≡ 0 mod 10
```

## Storage
- Table `workers` (columns as above; `custom_fields TEXT NOT NULL DEFAULT '{}'`; partial unique index on
  `(organization_id, email COLLATE NOCASE) WHERE email IS NOT NULL`).
- Table `worker_sensitive (worker_id BLOB PRIMARY KEY REFERENCES workers(id), organization_id BLOB NOT NULL,
  tin_enc BLOB, tin_type TEXT, dob_enc BLOB, bank_routing_enc BLOB, bank_account_enc BLOB, updated_at TEXT NOT NULL)`.
  Encrypt each value with `store.crypto.encrypt_str`. `workers.tin_last4` is updated in the same transaction.

Service fns (audit entity `"worker"`):
| fn | permission |
|---|---|
| `create_worker(store, actor, NewWorker)` | `WorkersWrite` |
| `get_worker(store, actor, id)` | `WorkersRead`, **or** `actor.is_self(id)` |
| `list_workers(store, actor, &WorkerFilter { status, worker_type, location_id, q })` | `WorkersRead`; `q` matches first/last/preferred name or email, case-insensitive |
| `update_worker_profile(store, actor, id, UpdateWorkerProfile)` | `WorkersWrite`, **or** self (self may edit everything in this struct) |
| `pub async fn apply_employment_change(tx: &mut Tx, actor, worker_id, EmploymentChange) -> Result<Worker>` | none here (callers check). Loads, applies, runs `validate_employment`, checks referenced ids, writes, audits `"employment_change"`. Does **not** commit. |
| `get_sensitive(store, actor, id) -> SensitiveData` | `SensitiveRead`, or self. Audits action `"view_sensitive"` with `None` before/after |
| `set_sensitive(store, actor, id, SensitiveData)` | `SensitiveWrite`, or self. Audit after-value is a **masked** copy (e.g. `"***-**-6789"`, bank `"****1234"`, DOB `"****-**-**"`) |

## API
- `GET /workers?status=&worker_type=&location_id=&q=`, `POST /workers` → 201
- `GET /workers/{id}`, `PATCH /workers/{id}` (profile fields only; employment fields in the body → 422)
- `GET /workers/{id}/sensitive`, `PUT /workers/{id}/sensitive`
- `GET /me/worker` → the caller's own worker record (404 if the user has no `worker_id`)

## Tests (minimum)
- core: employee without flsa_status rejected; contractor with flsa_status rejected; end before start;
  ABA checksum (`011000015` valid, `011000016` invalid); SSN/EIN format vs tin_type; DOB in future.
- store: create/list/filter/q search; duplicate email → Conflict; manager must exist and not be self;
  unknown legal_employer_id → Validation; sensitive round trip; audit for sensitive contains no plaintext
  (assert the audit JSON doesn't contain the SSN digits); Employee role reads self but not others;
  `apply_employment_change` switching employee → contractor requires clearing flsa_status.
- api: create 201, PATCH with `"status"` → 422, sensitive endpoints permission (manager 403), `/me/worker`.

## Done when
`cargo test --workspace` and `cargo clippy --workspace -- -D warnings` pass, and only the files above changed.
