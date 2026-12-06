# WP-413: Web — worker portal for time off and pay

Read `apps/web/src/App.tsx`, `components/Layout.tsx`, `components/ui.tsx`, `lib/api.ts`, and one finished page such as
`pages/PersonnelActionsPage.tsx` for the pattern (fetch with `api`, loading/error states, tables, forms). The v0.3–v0.5
web scaffold already added the routes, nav entries and empty pages listed below; you fill them in. Append your types to
`apps/web/src/lib/types.ts` (append only, under a `// WP-413` comment). Hide actions the API forbids (403) instead of
failing. Money shows as `$1,234.56` (Cents ÷ 100); minutes show as hours with 2 decimals.

## Files you own
- `apps/web/src/pages/{MyTimeOffPage,MyPayPage}.tsx`

## Pages (API: WP-401, 402, 404, 405, 407, 408). Phone-first as in WP-313.
- `/me/time-off` **MyTimeOffPage**: balances; request form (type, dates, partial-day hours, note) showing the balance
  after; my requests with cancel.
- `/me/pay` **MyPayPage**: pay results by run (`GET /me/pay`) with lines; contractors see payments (`GET /me/payments`);
  tax forms (`GET /me/tax-forms`) with download; submit a pay input (`POST /me/pay-inputs`: commission sale or unit
  count) and see its status.

## Done when
`cd apps/web && pnpm install --frozen-lockfile && pnpm build` passes (strict TypeScript, no `any`). Append CSS only to
`styles.css` under a `/* WP-413 */` comment.
