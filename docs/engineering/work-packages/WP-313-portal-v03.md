# WP-313: Web — worker portal for scheduling and time

Read `apps/web/src/App.tsx`, `components/Layout.tsx`, `components/ui.tsx`, `lib/api.ts`, and one finished page such as
`pages/PersonnelActionsPage.tsx` for the pattern (fetch with `api`, loading/error states, tables, forms). The v0.3–v0.5
web scaffold already added the routes, nav entries and empty pages listed below; you fill them in. Append your types to
`apps/web/src/lib/types.ts` (append only, under a `// WP-313` comment). Hide actions the API forbids (403) instead of
failing. Money shows as `$1,234.56` (Cents ÷ 100); minutes show as hours with 2 decimals.

## Files you own
- `apps/web/src/pages/{MyShiftsPage,MyClockPage,MyTimesheetPage,MyWorkLogsPage}.tsx`

## Pages (API: WP-302, 303, 305, 306, 308). Phone-first: single column below 600 px, buttons at least 44 px tall.
- `/me/shifts` **MyShiftsPage**: my upcoming shifts (`GET /me/shifts`); drop a shift; propose a swap (pick one of my
  shifts and a coworker shift from the board); open board (`GET /me/board`) with Claim / Request buttons; offers to me
  with Accept / Decline; my pending requests and swaps.
- `/me/clock` **MyClockPage**: big Clock in / Clock out / Start break / End break buttons driven by `GET /me/clock`;
  elapsed time ticking; optional shift picker when clocking in; today’s entries.
- `/me/timesheet` **MyTimesheetPage**: current period timesheet (`GET /me/timesheet`), days and totals, comment, Submit.
- `/me/work-logs` **MyWorkLogsPage** (contractors): my logs (`GET /me/work-logs`); add a log (date, description,
  hours or quantity, event optional).

## Done when
`cd apps/web && pnpm install --frozen-lockfile && pnpm build` passes (strict TypeScript, no `any`). Append CSS only to
`styles.css` under a `/* WP-313 */` comment.
