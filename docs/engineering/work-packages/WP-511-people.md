# WP-511: Web — people management (admin)

Read `apps/web/src/App.tsx`, `components/Layout.tsx`, `components/ui.tsx`, `lib/api.ts`, and one finished page such as
`pages/PersonnelActionsPage.tsx` for the pattern (fetch with `api`, loading/error states, tables, forms). The v0.3–v0.5
web scaffold already added the routes, nav entries and empty pages listed below; you fill them in. Append your types to
`apps/web/src/lib/types.ts` (append only, under a `// WP-511` comment). Hide actions the API forbids (403) instead of
failing. Money shows as `$1,234.56` (Cents ÷ 100); minutes show as hours with 2 decimals.

## Files you own
- `apps/web/src/components/{PerformancePanel,CorrectivePanel,TrainingPanel,OffboardingPanel}.tsx`
- `apps/web/src/pages/{CasesPage,CaseDetailPage,TrainingPage,OffboardingListPage}.tsx`

## Panels (the scaffold renders them on the worker page; each hides itself on 403)
- **PerformancePanel** (WP-501): feedback notes (visibility private/shared), 1:1s (date, agenda, notes, action items),
  goals with progress and check-ins.
- **CorrectivePanel** (WP-502): list; draft (level, reason, expectations, review date); issue; close with outcome.
- **TrainingPanel** (WP-504): standing (required items, status, expiry); add record (with certificate upload); verify.
- **OffboardingPanel** (WP-505): start offboarding (date, reason; shows the generated tasks), complete/waive tasks.

## Pages
- `/cases` **CasesPage** and `/cases/:id` **CaseDetailPage** (WP-503; human-only): list with status filter; new case;
  detail with parties, timeline entries (add note/evidence upload), assignment, status, outcome on close.
- `/training` **TrainingPage**: training items (create/edit, recurrence, required-for roles), assign, expiring list.
- `/offboarding` **OffboardingListPage**: open offboardings with progress.

## Done when
`cd apps/web && pnpm install --frozen-lockfile && pnpm build` passes (strict TypeScript, no `any`). Append CSS only to
`styles.css` under a `/* WP-511 */` comment.
