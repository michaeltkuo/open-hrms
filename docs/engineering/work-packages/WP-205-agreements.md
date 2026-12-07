# WP-205: Compensation agreements and pay lines

Read `../v0.2-design.md` first. PRD OFR-3, OFR-7, OFR-9, "Pay resolution". Tables `compensation_agreements`
and `pay_lines` from migration 0012 (scaffold).

## Files you own
- `crates/core/src/agreements.rs`, `crates/store/src/agreements.rs`, `crates/api/src/routes/agreements.rs`

## Core
```rust
pub enum PayBasis { Hourly, PerEvent, PerShift, Daily, Salary, ProjectFee, PerUnit, Commission } // snake_case, as_str/parse
pub enum CommissionBase { Booked, Collected }
#[serde(deny_unknown_fields)]
pub struct PayLineInput { pub role_id: Option<Uuid>, pub basis: PayBasis, pub amount: Cents,
    pub unit_label: Option<String>, pub commission_bps: Option<i32>, pub commission_base: Option<CommissionBase>,
    pub draw: Option<Cents>, #[serde(default)] pub overtime_eligible: bool, pub description: Option<String> }
pub struct PayLine { pub id: Uuid, /* + every PayLineInput field */ pub position: i32 }
#[serde(deny_unknown_fields)]
pub struct NewAgreement { pub effective_date: NaiveDate, pub lines: Vec<PayLineInput>, pub notes: Option<String> }
pub struct Agreement { id, organization_id, worker_id, version: i32, effective_date, notes, source_offer_id: Option<Uuid>,
    lines: Vec<PayLine>, created_by: Uuid, created_at, updated_at }
pub fn validate_new_agreement(a: &NewAgreement) -> Result<()>
pub fn resolve_pay_line<'a>(lines: &'a [PayLine], role_id: Option<Uuid>) -> Option<&'a PayLine>
pub enum Warning { BelowMinimumWage { line: usize, minimum: Cents }, NeedsOvertimeHandling { line: usize },
    EmployeeBasisForContractor { line: usize } }   // serde tag = "kind", snake_case
pub fn warnings(worker_type: WorkerType, flsa: Option<FlsaStatus>, lines: &[PayLineInput], state: &str, on: NaiveDate) -> Vec<Warning>
```
Validation (field names `lines[i].<field>`):
- 1..=20 lines; at most one line per `role_id` (including at most one with `role_id: None`, the default line).
- `amount` 0..=100_000_000 cents. `amount > 0` for every basis except `commission` (where it is an optional base).
- `per_unit`: `unit_label` 1..=40 chars required; otherwise it must be absent.
- `commission`: `commission_bps` 1..=10000 and `commission_base` required; `draw` optional ≥ 0; for other bases those
  three must be absent.
- `description` ≤ 200, notes ≤ 4000.
Resolution: line whose `role_id == role_id` → else the line with `role_id: None` → else `None`.
Warnings (never block saving):
- employee + `hourly` with amount below `hrms_core::rules::minimum_wage(state, on).cents` → BelowMinimumWage.
  (WP-201 builds `rules.rs` in parallel; the scaffold stub already has `minimum_wage` returning the federal rate,
  so code against that signature.)
- employee, flsa `non_exempt`, basis in per_event/per_shift/daily/project_fee and `overtime_eligible == false` →
  NeedsOvertimeHandling.
- contractor + `salary` → EmployeeBasisForContractor.

## Store
```rust
/// AgreementsWrite. Version = previous max + 1. Role ids must exist in the org (Validation on lines[i].role_id).
pub async fn create_agreement(store, actor, worker_id, input: NewAgreement) -> Result<(Agreement, Vec<Warning>)>
/// For offers (WP-210): same, inside the caller's transaction, with the source offer.
pub async fn create_agreement_in_tx(tx, actor, worker_id, input: NewAgreement, source_offer_id: Option<Uuid>) -> Result<Agreement>
pub async fn list_agreements(store, actor, worker_id) -> Result<Vec<Agreement>>   // newest version first
pub async fn get_agreement(store, actor, id) -> Result<Agreement>
/// The version in force on `on`: highest effective_date <= on (ties → highest version).
pub async fn current_agreement(store, actor, worker_id, on: NaiveDate) -> Result<Option<Agreement>>
```
Read: `AgreementsRead`, or self (`actor.is_self(worker_id)`). Write: `AgreementsWrite`. The worker's state for
warnings is the home location's state (FL if no location). Audit `create` with the full agreement.
Versions are never edited; an amendment is a new version.

## API
`GET /workers/{id}/agreements` · `POST /workers/{id}/agreements` → 201 `{"agreement": …, "warnings": […]}` ·
`GET /agreements/{id}` · `GET /workers/{id}/agreements/current?date=YYYY-MM-DD` (404 when none) ·
`POST /agreements/check` (AgreementsRead) body `{worker_type, flsa_status, state, date, lines}` → `{"errors": [...], "warnings": [...]}`
for the offer form.

## Tests (minimum)
Core: validation table (each basis: good + bad), resolution (role line, default fallback, none), warnings
(hourly $7.00 FL 2026 → below; per_event non-exempt → overtime; contractor salary). Store: v1 then v2 amendment;
current on dates before/after v2; self read ok, other employee 403; other org 404; unknown role → 422.
API: each route.

## Done when
`cargo test --workspace && cargo clippy --workspace -- -D warnings` pass.
