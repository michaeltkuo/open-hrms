# WP-314: API gaps found by the portal and admin web pages

The web builders (WP-311, WP-313, WP-501) found endpoints the pages need but the API lacks. Add them. No migration.

## Files you own
- `crates/core/src/scheduling.rs`, `crates/store/src/scheduling.rs`, `crates/api/src/routes/scheduling.rs`
- `crates/core/src/shift_board.rs`, `crates/store/src/shift_board.rs`, `crates/api/src/routes/shift_board.rs`
- `crates/store/src/feedback.rs`, `crates/api/src/routes/feedback.rs`

## Endpoints
1. **Names on worker shift lists.** `GET /me/shifts` and `GET /me/board` items gain `role_name`, `location_name`,
   `location_time_zone` and `event_name` (null when no event). Add a `MyShift` struct in core
   (`#[serde(flatten)] shift: Shift` + those fields) and use it for `/me/shifts`; add the same fields to `BoardItem`.
   Workers cannot read `/job-roles`, `/work-locations` or `/events`, so the names must come with the shift.
2. **`GET /me/roles`**: the job roles the signed-in worker may clock in under: the roles on their current
   compensation agreement's lines; if a line has no role (covers every role), all active job roles. Returns
   `[{id, name}]`. Any signed-in user with a linked worker; 403 without one.
3. **`GET /me/offers`**: the worker's `offered` assignments on published, future, non-cancelled shifts, as `MyShift`
   items plus `assignment_id`. Accept/decline still use `POST /shifts/{id}/offer/accept|decline`.
4. **`GET /me/drops`**: the worker's own `open` drops (`ShiftDrop` rows) so they can cancel them.
5. **`GET /shift-drops?status=open`** (`SchedulesRead`): open drops in the organization, newest first.
6. **`GET /me/swap-candidates?my_shift_id=`**: published future shifts with the same role as `my_shift_id`,
   assigned (status `assigned`) to exactly one other worker, starting within 30 days. Returns `MyShift` items plus
   `worker_id` and `worker_first_name` (preferred name if set, else legal first name; nothing else about the worker).
   `my_shift_id` must be a shift the caller is assigned to (else 404).
7. **`GET /goals/{id}/check-ins`**: check-ins of a goal, oldest first; same visibility as reading the goal.

Every query filters by organization. Reads only, so no audit rows (except where the module already audits reads).

## Tests
One store test per endpoint (happy path + an access refusal) and one HTTP test covering 1–6.

## Done when
`cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings` pass.
