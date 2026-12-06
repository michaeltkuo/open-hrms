# WP-216: Worker portal and public pages

Read `apps/web/src/App.tsx`, `pages/LoginPage.tsx`, `lib/api.ts`. Scaffold added the routes and empty pages.
API specs: WP-203 (invites/reset), WP-210 (public offer), WP-211 (`/me/onboarding`, `/forms`), WP-212 (`/me/policies`),
WP-206 (own documents), WP-205 (own agreement), personnel action history (WP-112).

## Files you own
- `apps/web/src/pages/{OfferPublicPage,InvitePage,ResetPage,ForgotPage,MyHomePage,MyOnboardingPage,MyPoliciesPage,MyDocumentsPage}.tsx`
- `apps/web/src/lib/types.ts` (append only)

## Public pages (no sign-in; plain fetch without the token)
- `/o/:token` **OfferPublicPage**: shows org name, start date, expiry and the letter in a sandboxed iframe (`srcDoc`);
  accept form: consent checkbox with the API's `consent_text`, typed full name, "Accept and sign"; decline link with
  optional reason. Shows a thank-you state with "Check your email to set up your account".
- `/invite/:token` **InvitePage**: shows email and org; password + confirm (≥ 10 chars); on success stores the token
  (`setToken`) and goes to `/me`.
- `/forgot` **ForgotPage** (link from LoginPage is already added by the scaffold): email → `POST /auth/forgot`,
  always shows "If that email has an account, a link is on its way."
- `/reset/:token` **ResetPage**: new password + confirm → `POST /public/password-resets/{token}` → sign in → `/me`.

## Portal (signed in; any role)
- `/me` **MyHomePage**: greeting from `GET /me/worker`; cards linking to onboarding (open task count), policies to
  acknowledge, documents; current agreement summary (`GET /workers/{id}/agreements/current`, hide on 404/403);
  personnel action history (`GET /workers/{id}/history`). A "More" list links to the later portal pages (they may still be
  stubs): `/me/shifts`, `/me/clock`, `/me/timesheet`, `/me/work-logs`, `/me/time-off`, `/me/pay`, `/me/growth`,
  `/me/training`, `/me/cases`, `/me/offboarding`.
- `/me/onboarding` **MyOnboardingPage**: my tasks (`GET /me/onboarding`); worker form tasks open a generic form rendered
  from `GET /forms` (text/date/choice/money/integer/bool; Ssn fields not used) with the attestation checkbox; upload
  tasks upload a document (`POST /documents` for my worker id, category by task key: i9→i9, w9/w4/g4→tax_form,
  certificate_of_insurance→certificate_of_insurance, else other) then complete with `document_id`; acknowledgement tasks
  link to `/me/policies`. A separate "Tax ID" card writes `PATCH /workers/{id}/sensitive {"tin","tin_type"}`.
- `/me/policies` **MyPoliciesPage**: each policy's HTML (sandboxed iframe), "I have read and agree" (+ typed name and
  consent when `requires_signature`) → `POST /policies/{id}/acknowledge {version, …}`.
- `/me/documents` **MyDocumentsPage**: my documents (`GET /documents?worker_id=`) with download.

## Done when
`cd apps/web && pnpm install --frozen-lockfile && pnpm build` passes (strict, no `any`). Pages must work on a phone-width
screen (single column below 600 px; append CSS to `styles.css` under a `/* portal */` comment).
