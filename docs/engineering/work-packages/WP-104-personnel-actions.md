# WP-104 Personnel actions

**Milestone:** v0.1 · **PRD:** §6.13 PA-1, PA-2, PA-5 · **Depends on:** WP-103 · **Agent:** builder (haiku) · **Wave 2**

Every employment change is a dated, approved record. Applying an approved action calls
`hrms_store::workers::apply_employment_change` in the same transaction.

## Files you own
- `crates/core/src/personnel_actions.rs`
- `crates/store/migrations/0007_personnel_actions.sql`
- `crates/store/src/personnel_actions.rs`
- `crates/api/src/routes/personnel_actions.rs`

## Domain
```rust
pub enum ActionType { Hire, Rehire, PayChange, RoleChange, Promotion, Transfer, ManagerChange,
                      TypeChange, LeaveStart, LeaveReturn, Termination, ProfileChange }       // snake_case
pub enum ActionStatus { Pending, Approved, Rejected, Applied, Cancelled }                     // snake_case
pub struct PersonnelAction {
    id, organization_id, worker_id: Uuid,
    action_type: ActionType,
    effective_date: NaiveDate,
    reason_code: String,          // required ≤50, e.g. "merit", "relocation", "voluntary_resignation"
    notes: Option<String>,        // ≤4000
    change: hrms_core::workers::EmploymentChange,   // what to apply (may be empty for PayChange/RoleChange in v0.1)
    status: ActionStatus,
    requested_by: Uuid, approved_by: Option<Uuid>, decided_at: Option<DateTime<Utc>>, applied_at: Option<DateTime<Utc>>,
    decision_note: Option<String>,
    created_at, updated_at,
}
```
Type-specific validation in core (`validate_new_action`):
- Termination: `change.status = Some(Terminated)` and `change.end_date` set (= effective_date or earlier).
- TypeChange: `change.worker_type` set.
- Transfer: at least one of legal_employer_id / home_location_id / department_id set.
- ManagerChange: `change.manager_id` set.
- LeaveStart → status Inactive; LeaveReturn → status Active (set automatically if absent).
- Hire/Rehire: status Active and start_date set.

## Service
- `request_action` (`PersonnelActionsWrite`) → Pending.
- `approve_action` (`PersonnelActionsApprove`): Pending → Approved; if `effective_date <= today` also apply now
  (call `apply_employment_change` in the same tx, set Applied). The requester may not approve their own action
  unless they are Owner.
- `reject_action` (`PersonnelActionsApprove`) with decision_note required.
- `cancel_action`: requester or approver, only while Pending.
- `apply_due_actions(store, organization_id, today)`: applies Approved actions with effective_date ≤ today
  (system actor). Called by the server at startup and daily (wiring done at integration).
- `list_actions(worker_id: Option, status: Option)` (`PersonnelActionsRead`), `get_action`.
- Audit entity `"personnel_action"`.

## API
`GET /personnel-actions?worker_id=&status=`, `POST /personnel-actions`, `GET /personnel-actions/{id}`,
`POST /personnel-actions/{id}/approve` `{ decision_note? }`, `/reject` `{ decision_note }`, `/cancel`.
`GET /workers/{id}/history` → that worker's actions, newest effective_date first (put this route in your file).

## Tests (minimum)
core: each type-specific rule. store: request → approve (past date) applies change to the worker; future date stays
Approved until `apply_due_actions`; self-approval blocked for HR admin but allowed for Owner; reject requires note;
cancel only when pending; Manager can request but not approve. api: full flow over HTTP.

## Done when
`cargo test --workspace` and `cargo clippy --workspace -- -D warnings` pass, and only the files above changed.
