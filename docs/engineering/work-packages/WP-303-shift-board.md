# WP-303: Shift board: claim, request, drop, swap, contractor gig offers (SCH-3..7)

Read `../v0.3-v0.5-design.md` and `WP-302-scheduling.md` first (it is merged). Migration **0023**.

## Files you own
- `crates/core/src/shift_board.rs`, `crates/store/src/shift_board.rs`, `crates/api/src/routes/shift_board.rs`,
  `crates/store/migrations/0023_shift_board.sql`

## Rules
- **Qualified**: a worker is qualified for a shift's role if their current agreement (`agreements::current_agreement`
  on the shift's local date) has a line with that `role_id`, or a default line (`role_id: None`). Contractors and
  employees alike. Not terminated.
- **Board** (`GET /me/board`): published, future, not-full shifts with fill method `claim` or `request` that the actor's
  worker is qualified for and not already on; plus dropped shifts (below). Each item says `action: "claim" | "request"`.
- **Claim** (`claim` shifts): first come, first served inside one transaction (`BEGIN IMMEDIATE` makes it safe):
  open slot → `scheduling::assign_in_tx(.., Assigned)`; else Conflict "shift is full". Emit `shift.claimed`.
- **Request** (`request` shifts): creates a `shift_requests` row (pending); managers (`SchedulesWrite`) `approve`
  (assigns; Conflict if full) or `decline`; withdraw by the worker. Emit `shift.requested`.
- **Drop**: an assigned worker offers their shift: `shift_drops` row (open); they stay assigned until someone qualified
  `take`s it (atomically: dropper's assignment → `dropped`, taker assigned). Dropper can cancel the drop. Shifts that
  start in less than 2 h can't be dropped (Conflict). Emit `shift.dropped`, `shift.taken`.
- **Swap**: worker A proposes swapping A's shift X with worker B's shift Y (`shift_swaps`: proposed → accepted by B →
  approved by a manager if `requires_approval` (org setting: always true in v0.3) → both assignments exchanged). Either
  can cancel before completion; both must still be assigned and qualified at completion. Emit `shift.swapped`.
- **Contractor gig offers** (SCH-7): a manager `offer`s a shift to specific contractors → assignments with status
  `offered` (don't count toward headcount); a contractor `accept`s (→ assigned if a slot is open, else Conflict) or
  `decline`s. Notify on offer.
- Notifications (`notify`) to the affected worker(s) and managers at each step. Self actions are human or agent with
  the worker's own token (agents allowed: these are low-risk).
- Conflict checks: call `hrms_store::conflicts::check_assignment(tx, org, shift_id, worker_id)` **if it exists in your
  base** (WP-304); otherwise skip and leave `// TODO(WP-304)`.

## API
`GET /me/board` · `POST /shifts/{id}/claim` · `POST /shifts/{id}/request` · `GET /shift-requests?status` ·
`POST /shift-requests/{id}/approve|decline|withdraw` · `POST /shifts/{id}/drop` · `POST /shift-drops/{id}/take|cancel` ·
`POST /shift-swaps {"my_shift_id","their_shift_id"}` · `POST /shift-swaps/{id}/accept|approve|cancel` · `GET /shift-swaps?status` ·
`POST /shifts/{id}/offer {"worker_ids"}` · `POST /shifts/{id}/offer/accept|decline`.

## Tests
board shows only qualified shifts; two claims for the last slot (sequential in test) → second 409; request approve/decline;
drop then take swaps the assignment; drop < 2h → 409; swap full flow and cancel; unqualified take → 422; contractor
offer accept/decline; permissions.

## Done when
`cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings` pass.
