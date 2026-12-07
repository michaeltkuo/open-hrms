# WP-514: API gaps found by the people-management pages

The web builders for WP-511 and WP-513 found reads the pages need but the API lacks. Add them, then use them in the
pages. Small Rust change plus small web change; no migration.

## Files you own
- Rust: `crates/store/src/cases.rs`, `crates/api/src/routes/cases.rs`, `crates/store/src/training.rs`,
  `crates/api/src/routes/training.rs`
- Web: `apps/web/src/pages/CaseDetailPage.tsx`, `apps/web/src/pages/MyTrainingPage.tsx`,
  `apps/web/src/components/PerformancePanel.tsx`; append only to `apps/web/src/lib/types.ts`

## Endpoints
1. **`GET /cases/{id}/parties`**: the case's parties (`CaseParty` list, oldest first). Same permission and visibility
   as `GET /cases/{id}` (`CasesAccess`, and the case must be visible to the caller: reuse the module's existing
   visibility helper and its `load_parties`). Write the same view audit row `get_case` writes.
2. **`GET /cases/assignees`**: people who may be assigned to a case: active users in the organization whose roles
   grant `CasesAccess` (owner, hr_admin, investigator; derive it from `hrms_core::auth`, not a hard-coded list).
   Returns `[{id, display_name, email}]` ordered by display name. Requires `CasesAccess`. Register this route so it
   does not collide with `/cases/{id}` (axum matches the static segment first; add a test).
3. **`GET /me/training-items`**: active training items for a worker to pick when uploading a certificate:
   `[{id, name, kind}]` (use the real field names of the training item struct). Any signed-in user with a linked
   worker; 403 without one.

## Web
- **CaseDetailPage**: list existing parties from endpoint 1 (refresh after adding one); remove the note saying they
  cannot be shown. Use endpoint 2 for the assignee picker for every role that can open the page (drop the owner-only
  `/users` call and its note).
- **PerformancePanel**: each goal's check-ins come from `GET /goals/{id}/check-ins` (already exists; returns check-ins
  oldest first; read `crates/core/src/feedback.rs` for the shape), loaded when the goal row is expanded, not only the
  ones made in this session.
- **MyTrainingPage**: the certificate item picker lists `GET /me/training-items`, not only the standing list.

## Tests
Store test per endpoint (happy path + refusal: no `CasesAccess`, case not visible, no linked worker), one HTTP test
covering all three including that `/cases/assignees` is not parsed as a case id.

## Done when
`cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings` pass, and `cd apps/web && pnpm build` passes.
