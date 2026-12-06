# WP-505: Offboarding (OFF-1..6)

Read `../v0.3-v0.5-design.md` first. Migration **0038**. Rules from `hrms_core::rules` (separation notice, GA DOL-800).

## Files you own
- `crates/core/src/offboarding.rs`, `crates/store/src/offboarding.rs`, `crates/api/src/routes/offboarding.rs`,
  `crates/store/migrations/0038_offboarding.sql`

## Model
```rust
pub enum Separation { Voluntary, Involuntary, EndOfContract, Retirement, Death, Other }
pub struct Offboarding { id, organization_id, worker_id, personnel_action_id: Option<Uuid>, separation, reason: String,
    notice_date: Option<NaiveDate>, last_day: NaiveDate, rehire_eligible: Option<bool>, status: Status /* open|complete|cancelled */,
    created_by, created_at, completed_at }
pub struct OffboardingTask { id, offboarding_id, key, title, assignee: String /* employer|worker|manager */, due_on: Option<NaiveDate>,
    status: TaskStatus /* open|done|waived */, note, completed_by, completed_at, position }
/// Pure: the task list for a worker type and state.
pub fn default_tasks(worker_type: WorkerType, state: &str, last_day: NaiveDate) -> Vec<(key, title, assignee, Option<NaiveDate>)>
```
Default tasks — employee: `final_timesheet` (manager, last_day), `final_pay` (employer, next regular pay date; v0.5 uses
last_day + 7 days and says so), `equipment_return` (worker, last_day), `access_removal` (employer, last_day),
`exit_interview` (employer, last_day, optional), `cobra_notice` (employer, last_day + 14 days; note "usually sent by the
benefits provider"), and in GA `separation_notice` "Georgia separation notice (DOL-800)" (employer, last_day + 3 days;
source from rules). Contractor: `agreement_end` (employer, last_day), `final_payment` (employer, last_day + 30),
`materials_return` (worker, last_day), `access_removal`.

## Store (`OffboardingManage`; read also `PersonnelActionsRead`; worker sees own worker-assigned tasks)
`start_offboarding(worker_id, input)` → also requests (not approves) a `termination` personnel action effective
`last_day` with change {status: terminated, end_date: last_day} via `personnel_actions::request_action`, unless
`personnel_action_id` is given; Conflict if an open offboarding exists. On start: release future shifts — run
`UPDATE shift_assignments SET status='dropped' WHERE worker_id=? AND shift_id IN (SELECT id FROM shifts WHERE starts_at > ?)`
(if the table doesn't exist yet, ignore that error), and cancel open time-off requests similarly (`time_off_requests`
status 'cancelled'; ignore if missing). Complete/waive tasks; when all required are done → complete; emit
`offboarding.started`, `offboarding.completed`. Former workers keep sign-in for `/me` pages (no change needed; note it).

## API
`POST /workers/{id}/offboarding` · `GET /workers/{id}/offboarding` · `GET /offboarding?status=open` ·
`POST /offboarding-tasks/{id}/complete|waive` · `GET /me/offboarding`.

## Tests
default task table (FL employee, GA employee incl. DOL-800, contractor); start creates pending termination; second start
→ 409; complete all → complete; worker sees only worker tasks; permissions.

## Done when
`cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings` pass.
