# WP-311: Web — scheduling (admin)

Read `apps/web/src/App.tsx`, `components/Layout.tsx`, `components/ui.tsx`, `lib/api.ts`, and one finished page such as
`pages/PersonnelActionsPage.tsx` for the pattern (fetch with `api`, loading/error states, tables, forms). The v0.3–v0.5
web scaffold already added the routes, nav entries and empty pages listed below; you fill them in. Append your types to
`apps/web/src/lib/types.ts` (append only, under a `// WP-311` comment). Hide actions the API forbids (403) instead of
failing. Money shows as `$1,234.56` (Cents ÷ 100); minutes show as hours with 2 decimals.

## Files you own
- `apps/web/src/pages/{SchedulePage,EventDetailPage,ShiftBoardAdminPage}.tsx`, `apps/web/src/components/ShiftForm.tsx`

## Pages (API: WP-302, WP-303, WP-304)
- `/schedule` **SchedulePage**: week view (Sunday–Saturday, prev/next/today) of events and shifts from
  `GET /events?from&to` and `GET /shifts?from&to`; filter by location and role; draft shifts look dashed; "New event" and
  "New shift" forms (`ShiftForm`: event optional, role, location, start/end local time, headcount, pay override);
  select draft shifts and "Publish" (`POST /shifts/publish`).
- `/events/:id` **EventDetailPage**: event fields (edit, cancel), its shifts with assigned workers; assign a worker
  (worker picker of active workers) → `POST /shifts/{id}/assign`; show returned conflict warnings in a yellow box and a
  409 conflict message in red; unassign; "Offer to contractors" (multi-select) → `POST /shifts/{id}/offer`.
- `/shift-board` **ShiftBoardAdminPage**: tabs Requests (`GET /shift-requests?status=pending`, approve/decline),
  Swaps (`GET /shift-swaps?status=accepted`, approve) and open drops.

## Done when
`cd apps/web && pnpm install --frozen-lockfile && pnpm build` passes (strict TypeScript, no `any`). Append CSS only to
`styles.css` under a `/* WP-311 */` comment.
