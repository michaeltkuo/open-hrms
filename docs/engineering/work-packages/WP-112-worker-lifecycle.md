# WP-112: Worker lifecycle integrity

Findings F4, F5, F6 in `../findings/2026-12-v0.1-trial.md`. Read them first, then WP-104's spec.

## Files you own
- `crates/core/src/personnel_actions.rs`
- `crates/core/src/workers.rs`: `NewWorker` / `validate_new_worker` only
- `crates/store/src/personnel_actions.rs`
- `crates/store/src/workers.rs`: `create_worker`, `apply_employment_change`, and a new fn `preview_employment_change`
  (do **not** change `check_refs`, `update_worker_profile` or the sensitive-data fns; WP-113 owns them)
- `crates/store/migrations/0008_personnel_action_failed.sql` (new)
- `crates/api/src/routes/personnel_actions.rs`
- `crates/api/src/routes/workers.rs`: tests only
- `apps/web/src/pages/WorkersPage.tsx`: remove the status picker from the Add worker form

## 1. Workers are created as candidates (F4)
`validate_new_worker`: `status` must be `Candidate` (error on field `status`:
`"new workers start as candidates; use a hire action to activate"`), and `end_date` must be `None`
(error on `end_date`: `"set by a termination action"`). `start_date` stays allowed (planned start).
Web: drop the status `<select>` from the Add worker form; don't send `status`.

## 2. Allowed fields per action type (F5)
In core add `pub fn allowed_change_fields(t: ActionType) -> &'static [&'static str]` (field names of
`EmploymentChange`) and check in `validate_new_action`: every field that is `Some` in `change` must be in the
list, else error on `change.<field>`: `"cannot be changed by a <action_type> action"`.

| Action type | Allowed fields |
|---|---|
| hire, rehire | status, start_date, end_date, worker_type, legal_employer_id, home_location_id, department_id, manager_id, flsa_status, contractor_entity, business_name |
| termination | status, end_date |
| type_change | worker_type, flsa_status, contractor_entity, business_name, legal_employer_id |
| transfer | legal_employer_id, home_location_id, department_id, manager_id |
| manager_change | manager_id |
| leave_start, leave_return | status |
| promotion, role_change | department_id, manager_id, flsa_status |
| pay_change | flsa_status |
| profile_change | home_location_id, department_id, business_name |

Extra rules: for `rehire`, `end_date` if present must be `Some(None)` (cleared); `normalize_change` for
`Rehire` sets `end_date = Some(None)` when absent.

## 3. Worker-state preconditions (F5)
Core: `pub fn check_precondition(t: ActionType, current: WorkerStatus) -> Result<()>`:
- hire: current must be `candidate`
- rehire: `terminated`
- termination: `active` or `inactive`
- leave_start: `active`; leave_return: `inactive`
- every other type: anything except `terminated`
Error: `Error::Conflict(format!("cannot {} a worker who is {}", t.as_str(), current.as_str()))`.
Table-driven unit test over all 12 types × 4 statuses.

Store: call it in `request_action` (current status), in `approve_action`, and in `apply_one`.

## 4. Full rules at approval (F6)
In `crates/store/src/workers.rs`, split `apply_employment_change` into:
```rust
/// Computes the worker after `change` and runs every check, without writing.
pub async fn preview_employment_change(tx: &mut Tx, actor: &Actor, worker_id: Uuid, change: &EmploymentChange)
    -> Result<(Worker, Worker)> // (before, after)
```
`apply_employment_change` calls it, then writes + audits as today. `approve_action` calls
`preview_employment_change` (inside its transaction) and fails with the same error the apply would give, so a
future-dated `type_change` to contractor that would fail on its date now fails at approval (422).

## 5. Failed status and revocation (F6)
- Migration `0008_personnel_action_failed.sql` rebuilds the table to allow status `failed`. Use exactly:
  ```sql
  -- WP-112: personnel actions can end as 'failed' (stale at their effective date).
  CREATE TABLE personnel_actions_new (
      id BLOB PRIMARY KEY,
      organization_id BLOB NOT NULL REFERENCES organizations(id),
      worker_id BLOB NOT NULL REFERENCES workers(id),
      action_type TEXT NOT NULL CHECK (action_type IN ('hire', 'rehire', 'pay_change', 'role_change', 'promotion',
          'transfer', 'manager_change', 'type_change', 'leave_start', 'leave_return', 'termination', 'profile_change')),
      effective_date TEXT NOT NULL,
      reason_code TEXT NOT NULL,
      notes TEXT,
      change TEXT NOT NULL DEFAULT '{}',
      status TEXT NOT NULL CHECK (status IN ('pending', 'approved', 'rejected', 'applied', 'cancelled', 'failed')),
      requested_by BLOB NOT NULL,
      approved_by BLOB,
      decided_at TEXT,
      applied_at TEXT,
      decision_note TEXT,
      created_at TEXT NOT NULL,
      updated_at TEXT NOT NULL
  );
  INSERT INTO personnel_actions_new SELECT * FROM personnel_actions;
  DROP TABLE personnel_actions;
  ALTER TABLE personnel_actions_new RENAME TO personnel_actions;
  CREATE INDEX personnel_actions_org ON personnel_actions (organization_id);
  CREATE INDEX personnel_actions_worker ON personnel_actions (organization_id, worker_id, effective_date);
  CREATE INDEX personnel_actions_due ON personnel_actions (organization_id, status, effective_date);
  ```
- Core: add `ActionStatus::Failed` ("failed").
- `apply_due_actions`: when `apply_one` fails with `Validation` or `Conflict`, mark the action `failed` in a new
  transaction, store the error message in `decision_note`, audit action `"fail"` as the system actor, and still
  report it in `ApplyReport.failed`. A failed action is never retried. `Internal` errors are left `approved`.
- `cancel_action`: also allowed when status is `approved` (not yet applied), but then the actor needs
  `PersonnelActionsApprove` (the requester alone is not enough). Pending stays as today.

## 6. Employees see their own history (F16)
`GET /workers/{id}/history`: allowed when `actor.is_self(id)` even without `PersonnelActionsRead`.
Change the store fn behind it accordingly.

## 7. Approve with an empty body (follow-up)
`POST /personnel-actions/{id}/approve` accepts no body / empty body (treat as `decision_note: None`).
Use `Option<Json<DecisionInput>>` or read `Bytes` and parse when non-empty.

## Tests (minimum)
Core: allow-list (pay_change carrying `status` → error on `change.status`); precondition table test; rehire
normalizes `end_date`.
Store: create worker with status active → Validation; hire a candidate → active; terminate a candidate → Conflict;
rehire an active worker → Conflict; leave_start on candidate → Conflict; future type_change to contractor that
violates `validate_employment` → approval fails; an approved future termination of a worker who is
terminated by another action before the date ends as `failed` with a note after `apply_due_actions`, and a
second `apply_due_actions` does not touch it; cancel an approved action (approver ok, plain requester 403).
API: approve with no body → 200; employee reads own history → 200, another worker's → 403; `POST /workers`
with `"status":"active"` → 422.
Existing tests that create workers as active must be changed to create a candidate then hire (or insert via
`apply_employment_change`). You may edit those tests in any file under `crates/` **only** to do that.

## Done when
`cargo test --workspace && cargo clippy --workspace -- -D warnings` and `cd apps/web && pnpm build` pass.
