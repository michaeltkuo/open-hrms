# WP-315: Use the WP-314 endpoints in the portal and admin pages

Web only. WP-313 and WP-311 built the worker portal and the shift-board admin page before the API had names,
offers, drops or swap candidates. Wire those in. No Rust changes.

## Files you own
- `apps/web/src/pages/MyShiftsPage.tsx`, `apps/web/src/pages/MyClockPage.tsx`, `apps/web/src/pages/ShiftBoardAdminPage.tsx`
- Append only: `apps/web/src/lib/types.ts`, `apps/web/src/styles.css`

## Types (append to lib/types.ts; mirror the Rust JSON exactly; check names first, reuse what exists)
- `MyShift`: every `Shift` field (flattened, not nested) plus `role_name: string`, `location_name: string`,
  `location_time_zone: string`, `event_name: string | null`. Read `crates/core/src/scheduling.rs`.
- `BoardItem` already exists: add the same four fields to it (edit the existing declaration; this is the one allowed
  edit outside appending).
- `MyOffer` = `MyShift & { assignment_id: Uuid }`; `SwapCandidate` = `MyShift & { worker_id: Uuid; worker_first_name: string }`;
  `JobRoleRef = { id: Uuid; name: string }`. `ShiftDrop` probably exists; check `crates/core/src/shift_board.rs`.

## Changes
1. **MyShiftsPage** (`/me/shifts`):
   - Shift cards show role name, location name and event name; times in `location_time_zone`.
   - New "Offers" section from `GET /me/offers` with Accept / Decline (`POST /shifts/{shift_id}/offer/accept|decline`).
   - New "My drops" section from `GET /me/drops` with Cancel (`POST /shift-drops/{id}/cancel`).
   - Swap: replace any free-text or ID entry with a picker filled from `GET /me/swap-candidates?my_shift_id=<id>`,
     showing date, time, role and `worker_first_name`; then `POST /shift-swaps` as today.
   - Invalidate the affected queries after each action.
2. **MyClockPage**: the role choice comes from `GET /me/roles` (not `/job-roles`, which workers cannot read). Today's
   shifts show role and location names. If `/me/roles` returns 403 (no linked worker), show "Your account is not
   linked to a worker" and hide the clock.
3. **ShiftBoardAdminPage**: new "Open drops" section from `GET /shift-drops?status=open` (needs schedules read),
   showing shift date and time, role, location and the dropping worker's name (from the data the page already loads).

## Done when
`cd apps/web && pnpm build` passes (strict TypeScript, no `any`).
