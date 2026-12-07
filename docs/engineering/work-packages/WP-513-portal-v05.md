# WP-513: Web — worker portal for people management

Read `apps/web/src/App.tsx`, `components/Layout.tsx`, `components/ui.tsx`, `lib/api.ts`, and one finished page such as
`pages/PersonnelActionsPage.tsx` for the pattern (fetch with `api`, loading/error states, tables, forms). The v0.3–v0.5
web scaffold already added the routes, nav entries and empty pages listed below; you fill them in. Append your types to
`apps/web/src/lib/types.ts` (append only, under a `// WP-513` comment). Hide actions the API forbids (403) instead of
failing. Money shows as `$1,234.56` (Cents ÷ 100); minutes show as hours with 2 decimals.

## Files you own
- `apps/web/src/pages/{MyGrowthPage,MyTrainingPage,MyCasesPage,MyOffboardingPage}.tsx`

## Pages (API: WP-501 to WP-505). Phone-first as in WP-313.
- `/me/growth` **MyGrowthPage**: shared feedback, shared 1:1s, my goals with check-ins (`GET /me/feedback`); my
  corrective actions with Acknowledge (`GET /me/corrective-actions`).
- `/me/training` **MyTrainingPage**: my assignments and records; upload a certificate.
- `/me/cases` **MyCasesPage**: report a concern (`POST /me/cases`: category, description, optional anonymous) and my
  cases’ status.
- `/me/offboarding` **MyOffboardingPage**: my offboarding tasks (return equipment, final forms) with status.

## Done when
`cd apps/web && pnpm install --frozen-lockfile && pnpm build` passes (strict TypeScript, no `any`). Append CSS only to
`styles.css` under a `/* WP-513 */` comment.
