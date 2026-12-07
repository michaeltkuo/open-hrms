# WP-504: Training and certifications (TRN-1..3)

Read `../v0.3-v0.5-design.md` first. Migration **0037**. Proof files are documents (WP-206, category `certification`).

## Files you own
- `crates/core/src/training.rs`, `crates/store/src/training.rs`, `crates/api/src/routes/training.rs`,
  `crates/store/migrations/0037_training.sql`

## Model
```rust
pub enum ItemKind { Training, Certification }
pub struct TrainingItem { id, organization_id, name, kind, description: Option<String>, valid_for_days: Option<i32> /* expiry */,
    required_for_role_ids: Vec<Uuid> /* JSON */, active, created_at, updated_at }
pub struct Record { id, organization_id, worker_id, item_id, completed_on: NaiveDate, expires_on: Option<NaiveDate>,
    document_id: Option<Uuid>, certificate_number: Option<String>, verified_by: Option<Uuid>, created_at }
pub struct Assignment { id, organization_id, worker_id, item_id, due_on: NaiveDate, status: AssignmentStatus /* open|done|cancelled */, assigned_by, created_at }
pub enum Standing { Current, ExpiringSoon /* ≤ 30 days */, Expired, Missing }
/// Pure: for each required item, the worker's standing on `today` from their records.
pub fn standing(items: &[TrainingItem], records: &[Record], role_ids: &[Uuid], today: NaiveDate) -> Vec<(Uuid, Standing)>
```
`expires_on` = completed_on + valid_for_days unless given. Recording a completion closes a matching open assignment.

## Store
`TrainingManage`: items CRUD, assign (notify worker), record completion for anyone, verify a record.
Read `TrainingRead` or self. Self (human) may record their own completion with a proof document (unverified).
`pub async fn worker_standing(store, actor, worker_id, today)` (required items = items whose required roles intersect
the role ids in the worker's current agreement lines). `expiring(within_days, today)`.
`send_expiry_reminders(store, org, today) -> usize` (30 and 7 days before; once each) — orchestrator wires it.
Emit `training.completed`, `certification.expiring`.

## API
`GET/POST /training-items` · `PATCH /training-items/{id}` · `POST /training-assignments` · `GET /training-assignments?worker_id&status` ·
`GET/POST /workers/{id}/training-records` · `POST /training-records/{id}/verify` · `GET /workers/{id}/training-standing` ·
`GET /training/expiring?within_days=30` · `GET /me/training`.

## Tests
standing table (current, expiring at 30 days, expired, missing, not required); completion closes assignment; self
record unverified; reminders once; permissions.

## Done when
`cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings` pass.
