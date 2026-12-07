# WP-312: Web — time, timesheets, work logs, pay periods, webhooks (admin)

Read `apps/web/src/App.tsx`, `components/Layout.tsx`, `components/ui.tsx`, `lib/api.ts`, and one finished page such as
`pages/PersonnelActionsPage.tsx` for the pattern (fetch with `api`, loading/error states, tables, forms). The v0.3–v0.5
web scaffold already added the routes, nav entries and empty pages listed below; you fill them in. Append your types to
`apps/web/src/lib/types.ts` (append only, under a `// WP-312` comment). Hide actions the API forbids (403) instead of
failing. Money shows as `$1,234.56` (Cents ÷ 100); minutes show as hours with 2 decimals.

## Files you own
- `apps/web/src/pages/{TimeEntriesPage,TimesheetsPage,TimesheetDetailPage,WorkLogsPage,PaySchedulesPage,WebhooksPage}.tsx`

## Pages (API: WP-301, 305, 306, 308, 309)
- `/time` **TimeEntriesPage**: filter worker/date range; table (worker, date, in, out, breaks, total, source, status);
  add entry for a missed punch (reason required); edit (reason required) and void; "History" drawer from
  `GET /time-entries/{id}/history`.
- `/timesheets` **TimesheetsPage**: pick pay schedule + period; table of timesheets with status, regular, OT, double
  time; checkboxes + "Approve selected" (`/timesheets/bulk-approve`); row opens `/timesheets/:workerId/:periodId`
  **TimesheetDetailPage** (`GET /workers/{id}/timesheets/{period_id}`): days, entries, weekly OT breakdown, comments,
  approve/reject (reason).
- `/work-logs` **WorkLogsPage**: pending work logs (contractor, date, description, quantity/hours, amount); approve/reject.
- `/pay-schedules` **PaySchedulesPage**: list/create/edit schedules (frequency, anchor date, pay-date offset); "Generate
  periods through" a date; periods table.
- `/webhooks` **WebhooksPage** (Owner only; hide for others): list/create (url, events multi-select), active toggle,
  rotate secret (show the new secret once), send test, deliveries table (status, attempts, response code).

## Done when
`cd apps/web && pnpm install --frozen-lockfile && pnpm build` passes (strict TypeScript, no `any`). Append CSS only to
`styles.css` under a `/* WP-312 */` comment.
