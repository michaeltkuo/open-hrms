# WP-215: Web admin: templates, offers, onboarding, policies

Read `apps/web/src/pages/EmployersPage.tsx`, `lib/api.ts`, `components/ui.tsx`. Scaffold added routes, nav and empty
pages. API specs: WP-209, WP-210, WP-211, WP-212.

## Files you own
- `apps/web/src/pages/{TemplatesPage,OffersPage,OfferEditPage,OnboardingPage,PoliciesPage}.tsx`
- `apps/web/src/components/OnboardingPanel.tsx` (scaffold stub, rendered on the worker page)
- `apps/web/src/lib/types.ts` (append only)

## Build
- **TemplatesPage** (`/templates`): list; "Install starter templates" (`POST /templates/defaults`); edit form with name,
  kind, body `<textarea>`; a list of merge fields to click-insert; "Preview" renders `POST /templates/preview` HTML in a
  sandboxed `<iframe sandbox="" srcDoc=…>`.
- **OffersPage** (`/offers`): list with status filter; "New offer" → `/offers/new`.
- **OfferEditPage** (`/offers/new`, `/offers/:id`): candidate fields; worker type (switches flsa vs contractor fields
  and the label "Legal employer" ↔ "Contracting entity"); employer/location/department/manager/template/role selects;
  pay lines editor (same as AgreementsPanel: copy its line editor component code into this file); start date, expires on,
  custom clauses. Live `POST /agreements/check` on pay-line change shows warnings. Buttons: Save draft, Preview letter
  (iframe of `GET /offers/{id}/letter`), Send (confirm), Void (prompt reason). Sent/accepted offers are read-only with
  status, dates and links to the worker and signed document.
- **OnboardingPage** (`/onboarding`): open checklists with progress bar (done/total), overdue count, link to worker.
- **OnboardingPanel** (props `{ workerId: string }`): checklist tasks with status, due date (red when overdue), assignee;
  employer tasks get a "Complete" form rendered from `GET /forms` definitions (generic renderer: text/date/choice/money/
  integer/bool fields) plus attestation checkbox when the form has one; "Waive" (prompt note); "Add task"; "Start
  onboarding" (start date) when none exists; "View answers" for HR (`GET /onboarding-tasks/{id}/answers`).
- **PoliciesPage** (`/policies`): list; create/edit (title, body textarea, worker types checkboxes, required at
  onboarding, requires signature); Publish (confirm "workers must acknowledge again"); acknowledgement status table.

## Done when
`cd apps/web && pnpm install --frozen-lockfile && pnpm build` passes (strict, no `any`).
