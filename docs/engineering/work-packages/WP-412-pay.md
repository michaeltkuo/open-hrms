# WP-412: Web — pay (admin)

Read `apps/web/src/App.tsx`, `components/Layout.tsx`, `components/ui.tsx`, `lib/api.ts`, and one finished page such as
`pages/PersonnelActionsPage.tsx` for the pattern (fetch with `api`, loading/error states, tables, forms). The v0.3–v0.5
web scaffold already added the routes, nav entries and empty pages listed below; you fill them in. Append your types to
`apps/web/src/lib/types.ts` (append only, under a `// WP-412` comment). Hide actions the API forbids (403) instead of
failing. Money shows as `$1,234.56` (Cents ÷ 100); minutes show as hours with 2 decimals.

## Files you own
- `apps/web/src/pages/{PayRunsPage,PayRunDetailPage,PayInputsPage,ContractorPaymentsPage,YearEndPage,ExportProfilesPage}.tsx`

## Pages (API: WP-404 to WP-408)
- `/pay-runs` **PayRunsPage**: list (period, status, totals); create for a pay period.
- `/pay-runs/:id` **PayRunDetailPage**: Build / Rebuild, per-worker totals table expanding to lines (earning type, hours,
  rate, amount, source); warnings list; Lock (confirm dialog); after lock: "Export" (profile picker → download via
  `fetch` + blob) and "Worksheet" (opens the HTML in a new tab).
- `/pay-inputs` **PayInputsPage**: pending inputs (commission sales, unit counts, bonuses, reimbursements); approve/reject; add.
- `/contractor-payments` **ContractorPaymentsPage**: list with filters; record payment (worker, date, amount, method,
  memo, linked work logs); void (reason).
- `/year-end` **YearEndPage**: year + legal employer picker; Prepare; forms table (kind, worker, amount, status, notes);
  set status, attach a filed document (upload with category tax_form); "Download 1099-NEC CSV" (hidden without
  SensitiveRead).
- `/export-profiles` **ExportProfilesPage**: builtins (read only) and custom profiles (column picker, headers, earning
  codes, granularity).

## Done when
`cd apps/web && pnpm install --frozen-lockfile && pnpm build` passes (strict TypeScript, no `any`). Append CSS only to
`styles.css` under a `/* WP-412 */` comment.
