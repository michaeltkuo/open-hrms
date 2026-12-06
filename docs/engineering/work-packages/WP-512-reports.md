# WP-512: Web — reports, compliance, terminology

Read `apps/web/src/App.tsx`, `components/Layout.tsx`, `components/ui.tsx`, `lib/api.ts`, and one finished page such as
`pages/PersonnelActionsPage.tsx` for the pattern (fetch with `api`, loading/error states, tables, forms). The v0.3–v0.5
web scaffold already added the routes, nav entries and empty pages listed below; you fill them in. Append your types to
`apps/web/src/lib/types.ts` (append only, under a `// WP-512` comment). Hide actions the API forbids (403) instead of
failing. Money shows as `$1,234.56` (Cents ÷ 100); minutes show as hours with 2 decimals.

## Files you own
- `apps/web/src/pages/{ReportsPage,CompliancePage,TermsPage}.tsx`

## Pages (API: WP-506, 507, 508)
- `/reports` **ReportsPage**: report picker (hours, labor-cost, overtime, ytd-earnings, onboarding, headcount), date range,
  group-by where the report supports it; renders `{columns, rows}` as a table; "Download CSV" (`format=csv`).
  Audit export: worker + range → downloads the JSON.
- `/compliance` **CompliancePage**: counts (overdue, due soon) and the item list with severity badges and links; CSV.
- `/settings/terms` **TermsPage**: terminology overrides (key, default, your term; reset) and starter kits with Install.

## Done when
`cd apps/web && pnpm install --frozen-lockfile && pnpm build` passes (strict TypeScript, no `any`). Append CSS only to
`styles.css` under a `/* WP-512 */` comment.
