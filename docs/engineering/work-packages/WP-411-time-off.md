# WP-411: Web — time off (admin)

Read `apps/web/src/App.tsx`, `components/Layout.tsx`, `components/ui.tsx`, `lib/api.ts`, and one finished page such as
`pages/PersonnelActionsPage.tsx` for the pattern (fetch with `api`, loading/error states, tables, forms). The v0.3–v0.5
web scaffold already added the routes, nav entries and empty pages listed below; you fill them in. Append your types to
`apps/web/src/lib/types.ts` (append only, under a `// WP-411` comment). Hide actions the API forbids (403) instead of
failing. Money shows as `$1,234.56` (Cents ÷ 100); minutes show as hours with 2 decimals.

## Files you own
- `apps/web/src/pages/{TimeOffPage,TimeOffSettingsPage}.tsx`, `apps/web/src/components/TimeOffPanel.tsx`

## Pages (API: WP-401, WP-402)
- `/time-off` **TimeOffPage**: tabs Requests (pending first; approve / deny with reason; show balance after) and
  Calendar (month grid from `GET /time-off/calendar`, holidays shaded).
- `/time-off/settings` **TimeOffSettingsPage**: types (create/edit), policies (accrual method and rate, cap, carryover,
  waiting period, eligibility by worker type), holidays (list per year, add, "Add federal holidays" for a legal
  employer and year).
- **TimeOffPanel** (the scaffold renders it on the worker page): balances by type, ledger, "Adjust" form (hours,
  reason).

## Done when
`cd apps/web && pnpm install --frozen-lockfile && pnpm build` passes (strict TypeScript, no `any`). Append CSS only to
`styles.css` under a `/* WP-411 */` comment.
