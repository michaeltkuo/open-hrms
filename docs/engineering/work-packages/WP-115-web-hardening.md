# WP-115: Web UI: personnel actions and edit forms

Finding F15 in `../findings/2026-12-v0.1-trial.md`. Runs after WP-112 is merged (it uses the `failed` status,
approved-action cancel and empty approve body). Web only.

## Files you own
- `apps/web/src/pages/WorkerDetailPage.tsx`
- `apps/web/src/pages/PersonnelActionsPage.tsx` (new)
- `apps/web/src/pages/{JobRolesPage,DepartmentsPage,EmployersPage,LocationsPage,WorkersPage}.tsx`
- `apps/web/src/App.tsx`, `apps/web/src/components/Layout.tsx` (one route + one nav item)
- `apps/web/src/lib/types.ts` (add types), `apps/web/src/components/ui.tsx` (add small shared components only)
- `apps/web/src/styles.css` (append only)

Read `EmployersPage.tsx` (the reference page) and `lib/api.ts` first. Use TanStack Query and the existing
`Field`, `ErrorBanner`, `Table`, `PageHeader` components. API reference: `crates/api/src/routes/personnel_actions.rs`.

## 1. Personnel actions
- New page `/personnel-actions` (nav label "Personnel actions", placed after "Workers"): a status filter
  (pending default, approved, applied, rejected, cancelled, failed, all) and a table: worker name (link to
  `/workers/:id`), type, effective date, status, reason, requested at. Row buttons: Approve / Reject (reject asks
  for a note via `window.prompt`; empty → don't send) for `pending`; Cancel for `pending` and `approved`.
  Show API errors with `ErrorBanner`.
- Worker page: a "History" section (`GET /workers/{id}/history`) listing actions like the table above, and a
  "Request a change" form: action type `<select>` (all 12 types), effective date, reason code, notes, and the
  change fields **allowed for the chosen type** (table in `WP-112-worker-lifecycle.md` §2). Use selects fed by
  `/legal-employers`, `/work-locations`, `/departments`, `/workers` for ids. For hire/rehire default status
  `active`; for termination default status `terminated` and require end date. POST `/personnel-actions`.
- Replace the worker page's text saying changes go through personnel actions with a pointer to this form.

## 2. Edit forms
Job roles, departments, employers and locations: each table row gets an "Edit" button that opens the same form
used for create, pre-filled, and saves with PATCH to `/<resource>/{id}`. Send only changed fields; send `null`
for a cleared optional field. Cancel button closes the form. After save, invalidate the list query.

## 3. Wording
In the worker form and worker page, when `worker_type` is `contractor`, label the legal employer field
"Contracting entity" (keep "Legal employer" for employees). Job roles page: under the default rate input add
helper text "Default only; a person's pay comes from their agreement."

## 4. Types
In `lib/types.ts`: remove `status` from `NewWorker` (WorkersPage currently uses `Omit<NewWorker, "status">`; drop
that), add `"failed"` to the personnel action status type.

## 5. Locations form reset
After a successful create on the Locations page, reset every input (copy how `EmployersPage` resets).

## Done when
`cd apps/web && pnpm install --frozen-lockfile && pnpm build` passes (TypeScript strict, no `any`), and
`cargo test --workspace` still passes (no Rust changes expected).
