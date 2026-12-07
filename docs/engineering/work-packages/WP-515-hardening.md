# WP-515: v0.5 hardening (deferred findings)

Runs after WP-509 (it edits the same store modules). Fixes the small gaps the builders reported. Migration **0041**.

## Files you own
`crates/core/src/roles.rs`, `crates/store/src/roles.rs`, `crates/store/src/organization.rs`,
`crates/store/src/time_off_requests.rs`, `crates/store/src/timesheets.rs`, `crates/store/src/offboarding.rs`,
`crates/api/src/routes/offboarding.rs`, `crates/store/migrations/0041_hardening.sql`, and `apps/web/src/lib/types.ts`
(cleanup only, item 6). Plus the test modules inside those files.

## Items
1. **Role pay bases.** Add `PerUnit` (`per_unit`) and `Commission` (`commission`) to `hrms_core::roles::PayBasis`
   (same spellings agreements use). SQLite cannot alter a CHECK: migration 0041 rebuilds `job_roles` with the widened
   CHECK (create new table, copy rows, drop old, rename; recreate its indexes; `PRAGMA foreign_keys` stays as the
   migrator sets it, so read how earlier migrations rebuild a table if any do). Add a store test creating a role with
   each new basis. Update the web `PayBasis` union in `lib/types.ts` if it exists.
2. **Location under an inactive employer.** `update_work_location` may change a location under an inactive employer
   when the only change is `active: false` (deactivating). Every other change, and creating, stays refused. Test both.
3. **Notify on time-off denial and timesheet approval/rejection.** After `deny_time_off_request` commits, and when a
   timesheet is approved or rejected, notify the worker the same way approval of time off already notifies (find the
   existing notification call in these modules or in `notifications.rs` and reuse it; in-app if the worker has a user).
   Links: `/me/time-off` and `/me/timesheet`. Test that a notification row exists.
4. **No self-approval.** A user may not approve or reject their own timesheet (`actor.worker_id == timesheet worker`),
   even with the permission: Forbidden "you cannot approve your own timesheet". Same rule for approving or denying their
   own time-off request. Test both.
5. **Cancel an offboarding.** `POST /offboardings/{id}/cancel {reason}` (`OffboardingManage`, human only): allowed while
   status is open (read the real status names); sets it cancelled, waives its open tasks with the reason, and cancels
   the linked termination personnel action if it is still pending (use the personnel-actions `_in_tx` helper if one
   exists, else leave it and say so). Does not restore released shifts. Audited. Test it.
   **Approved future time off at offboarding:** when offboarding starts, approved time-off requests that start after the
   last day are cancelled through the same path an approver's cancel uses (so the hours return to the balance),
   inside the offboarding transaction (use or add an `_in_tx` helper in `time_off_requests.rs`). Test the balance.
6. **Web types cleanup.** `apps/web/src/lib/types.ts` declares `TrainingItemStanding`, `CurrentUser`, `ShiftSwap`,
   `OnboardingTask` and `OnboardingChecklist` more than once (TypeScript merges them). Keep one declaration of each with
   the union of fields that matches the Rust JSON; `cd apps/web && pnpm build` must still pass.

7. **Scopes in the web app.** On the users page (`apps/web/src/pages/UsersPage.tsx` or wherever users are listed; you
   own that file for this item), a user with the manager role gets a "Scope" section: list `GET /users/{id}/scopes`,
   add (kind department / work_location / legal_employer, then pick from that list), remove (`DELETE /user-scopes/{id}`).
   Owner only (UsersManage). Note under it: "Managers see their reports plus these."

## Done when
`cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings` and `cd apps/web && pnpm build` pass.
