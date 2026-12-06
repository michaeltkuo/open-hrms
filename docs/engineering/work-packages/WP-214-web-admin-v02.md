# WP-214: Web admin for v0.2 platform features

Read `apps/web/src/pages/EmployersPage.tsx` (reference page), `lib/api.ts`, `components/ui.tsx`. The scaffold already
added routes, nav items and empty page files. API specs: WP-202, 203, 205, 207, 208, 206.

## Files you own
- `apps/web/src/pages/{NotificationsPage,UsersPage,PendingActionsPage,ImportPage,DocumentsPage}.tsx`
- `apps/web/src/components/NotificationBell.tsx` (scaffold stub, rendered in the header by `Layout.tsx`)
- `apps/web/src/components/AgreementsPanel.tsx` (scaffold stub, rendered on the worker page)
- `apps/web/src/lib/types.ts` (append types only)

## Build
- **NotificationBell**: unread count (`GET /notifications/unread-count`, refetch every 60 s) linking to `/notifications`.
- **NotificationsPage**: list, unread bold, "Mark all read", click marks read and follows `link`.
- **UsersPage** (`/users`): list users (`GET /users`), create user form (email, display name, roles multi-select,
  optional worker select), "Send invite" per user (`POST /users/{id}/invite`). Note at top: agent tokens are created by
  the owner from the API/CLI.
- **PendingActionsPage** (`/pending-actions`): pending list with summary, kind, requested at; Approve / Reject (note via
  `window.prompt`, required).
- **ImportPage** (`/import`): profile select (`GET /import-profiles`), legal employer select, default worker type,
  "hire workers whose start date has passed" checkbox, file input (read as text with `FileReader`), "Check file"
  (dry run) shows the row table (row, name, status, errors); "Import" runs it for real after a confirm.
- **DocumentsPage** (`/documents`): filter by worker and category; upload form (file → base64 via `FileReader`
  `readAsDataURL`, strip prefix; worker, category, title, expires on, confidential checkbox); download link
  (fetch with the token, `Blob`, object URL); archive button; an "Expiring in 30 days" section.
- **AgreementsPanel** (props `{ workerId: string; workerType: string }`): current agreement and history
  (`GET /workers/{id}/agreements`), "New version" form with pay lines (basis select incl. per_unit with unit label and
  commission with % and booked/collected; amount as dollars → cents; role select; overtime eligible) and effective date;
  show returned warnings in a yellow box.
Money input: dollars string → integer cents (`Math.round(parseFloat(x) * 100)`), display with
`(c/100).toLocaleString("en-US", {style: "currency", currency: "USD"})`. Commission: percent → basis points.

## Done when
`cd apps/web && pnpm install --frozen-lockfile && pnpm build` passes (strict, no `any`).
