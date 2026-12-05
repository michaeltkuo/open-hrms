# WP-107 Web UI: roles, departments, workers, custom fields

**Milestone:** v0.1 · **PRD:** §6.1–6.3 · **Depends on:** WP-101, 102, 103, 105 merged · **Agent:** builder (haiku) · **Wave 2**

## Files you own
- `apps/web/src/pages/JobRolesPage.tsx`, `DepartmentsPage.tsx`, `WorkersPage.tsx`, `WorkerDetailPage.tsx`, `CustomFieldsPage.tsx`
- `apps/web/src/lib/types.ts` (append types; don't change existing ones)
- `apps/web/src/App.tsx` (add routes), `apps/web/src/components/Layout.tsx` (add NAV entries)

Copy `EmployersPage.tsx`. Use only components from `components/ui.tsx`; no new npm packages.
Read the Rust types in `crates/core/src/{roles,departments,workers,custom_fields}.rs` to write matching TS types.

## Pages
- **Job roles**: table (name, pay basis, default rate as dollars, eligibility, status) + create form. Rates are entered in
  dollars and sent as cents (`Math.round(parseFloat(x) * 100)`).
- **Departments**: indented tree by parent + create form with parent select.
- **Workers**: filters (status, type, search box), table (name, type, status, employer, location), "Add worker" form
  that shows FLSA status for employees and entity/business name for contractors.
- **Worker detail** (`/workers/:id`): profile card with edit form (PATCH), employment summary (read-only), and a
  "Sensitive data" panel that is hidden until "Reveal" is clicked (GET `/sensitive`), with a form to update it (PUT).
- **Custom fields**: grouped by entity; create form with options input for Select (comma-separated).

## Done when
`cd apps/web && pnpm build` passes with no type errors. Manually check with `hrms serve` + `pnpm dev` that each page
loads and creates a record (describe what you checked in your report).
