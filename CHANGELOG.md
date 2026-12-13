# Changelog

All notable changes to Open HRMS are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project uses
[Semantic Versioning](https://semver.org/spec/v2.0.0.html) as described in
[docs/engineering/RELEASING.md](docs/engineering/RELEASING.md).

Each entry names the work package (WP) that delivered it; specs are in
`docs/engineering/work-packages/`.

## [Unreleased]

### Changed
- Web: refreshed design system. Neutral palette with a single blue accent (one set of tokens to rebrand), automatic dark mode, a grouped sidebar with icons that collapses into a menu on phones, status badges, empty states, side-panel forms instead of always-open forms under each table, tabs on detail pages, and documented UI conventions in `docs/engineering/README.md`. Workers is now the landing page.

### Security
- Upgraded the email library (`lettre` 0.11.25 to 0.11.26) to fix RUSTSEC-2026-0665 to RUSTSEC-2026-0669 (SMTP command and header injection, path traversal in the file transport, MIME boundary prediction, and a line-ending denial of service); the dependency audit in CI passes again.
- Upgraded the JSON parser (`serde_json` 1.0.154 to 1.0.157) to fix RUSTSEC-2026-0649 and RUSTSEC-2026-0650, which affect parsing of untrusted JSON; the dependency audit in CI passes again.

## [0.5.0] - 2026-12-07

_People management & agents. Versions 0.1.1 to 0.5.0 were built together and ship in this one release; their sections below record what each milestone added._

### Added
- Feedback, 1:1s and goals: private, shared or HR-only notes, one-on-one meetings with action items, and goals with check-ins (`/workers/{id}/feedback`, `/one-on-ones`, `/goals`, `/me/feedback`) (WP-501).
- HR cases: confidential case files with case numbers, parties, an append-only timeline and outcomes, visible only to owners, HR admins and assigned investigators, never to the people involved; workers can report a concern and see its status (`/cases`, `/me/cases`) (WP-503).
- Training and certifications: training items with renewal periods, assignments, completion records with proof, standing per worker (current, expiring, expired) and reminders 30 and 7 days before expiry (`/training-items`, `/me/training`) (WP-504).
- Offboarding: starting a separation requests the termination and builds a task list (final pay, equipment, access, COBRA notice, Georgia's DOL-800 separation notice), releases future shifts and cancels pending time off (`/workers/{id}/offboarding`, `/me/offboarding`) (WP-505).
- Terminology: rename terms such as Worker, Event or Shift to fit your business, and starter kits (events studio, retail store, professional office) that add typical roles in one step (`/terms`, `/starter-kits`) (WP-508).
- Corrective actions and PIPs: verbal and written warnings, final warnings and performance improvement plans with expectations and review dates, issued to the worker, who acknowledges receipt with an e-signature (not agreement), and closed with an outcome (WP-502).
- Web: performance, corrective action, training and offboarding panels on the worker page, and HR cases, training catalogue and open offboardings pages (WP-511).
- Worker portal: my growth (shared feedback, 1:1s, goals with check-ins, corrective actions to acknowledge), my training with certificate upload, report a concern and my cases, and my offboarding tasks (WP-513).
- People pages: case parties listed, investigators and HR admins pickable as case assignees, goal check-ins loaded from the server, and workers can certify any active training item (`GET /cases/{id}/parties`, `/cases/assignees`, `/me/training-items`) (WP-514).
- Manager scoping: a user whose only elevated role is manager now sees and acts on only the workers who report to them (directly or through their reports) plus any departments, locations or legal employers granted to them (`/users/{id}/scopes`). This covers workers, personnel actions, shifts, time entries, timesheets, time off, feedback, training and offboarding. Owners, HR admins, payroll admins and accountants are unchanged (WP-509).
- Hardening: job roles can be paid per unit or by commission; a location under an inactive employer can be deactivated; workers are notified when time off is denied and when a timesheet is approved or rejected; nobody can approve their own timesheet or time off; an offboarding can be cancelled (`POST /offboardings/{id}/cancel`), which waives its open tasks and cancels the termination it requested; approved time off after the last day is cancelled and returned to the balance when offboarding starts; owners set manager scopes on the users page (WP-515).
- Compliance dashboard: overdue and due-soon I-9s, new-hire reports, E-Verify, work authorization and document expiry, certifications, unacknowledged policies and offboarding tasks, with CSV export (`GET /compliance`) and a daily digest to onboarding managers when anything is overdue (WP-507).
- Background jobs: one hourly pass per organization applies due personnel actions, expires offers, sends onboarding and training reminders, grants annual time off, expires time off above carryover at year end and sends the compliance digest; an end-to-end test drives offer, acceptance, invite, onboarding, hire, shift, clock, timesheet, pay run and export through the API (WP-217).
- MCP tools for v0.5: goals, check-ins, one-on-ones and feedback notes, training items, assignments, standing and expiring certifications, offboarding, reports, compliance items and terms. HR cases and the audit export stay with people (WP-510).
- Reports: hours, labor cost per event (scheduled vs actual), overtime, year-to-date earnings, onboarding status and headcount with turnover, as JSON or CSV (`GET /reports/{name}`), and a per-worker audit export of time, timesheets, pay lines, agreements, personnel actions and audit rows for a wage claim (WP-506).
- Web: reports with CSV download and the per-worker audit export, the compliance dashboard, and terminology with starter kits (WP-512).

## [0.4.0] - 2026-12-07

_Time off & pay._

### Added
- Time-off requests: request by day or part day, holidays skipped, balance checked, approve or deny, cancel (returns the hours), and a team calendar (WP-402).
- Pay calculation engine: turns time, shifts, work logs, commissions, units, bonuses, reimbursements, time off and holidays into pay lines with overtime on the regular rate and minimum-wage make-up, and explains each line (WP-403).
- Pay runs: build a period's run from approved time, work logs, pay inputs, time off and holidays; review per worker with warnings; lock (re-checks, locks time, closes the period, accrues time off, notifies workers); back-dated rate changes pay a retro line once; workers see their pay at `/me/pay` after lock (WP-404).
- Export profiles: a generic CSV and a Patriot pay-entry layout built in, custom profiles with columns, earning codes and date format; export a locked pay run as CSV (re-download allowed) and print a pay-entry worksheet to key into payroll (WP-406).
- Year-end center: prepare W-2 and 1099-NEC forms per legal employer from locked pay runs and contractor payments (threshold $600 for 2025, $2,000 for 2026; card payments excluded; missing TINs flagged), track filing and delivery, export a 1099-NEC CSV for a filing service, and workers see their delivered forms at `/me/tax-forms` (WP-408).
- Web: pay runs (create, build, review per worker, lock, export, worksheet), pay inputs to approve, contractor payments with linked work logs, the year-end center with tax-form uploads and the 1099-NEC CSV, and export profile editing (WP-412).
- MCP tools for v0.4: time-off types, balances, requests (create, approve, deny) and the team calendar, holidays, pay schedules, pay runs (list, create, build), pay inputs, contractor payments and the year-end summary. Locking, exporting and voiding stay with people (WP-409).
- Worker portal: my time-off balances and requests, my pay by run with explanations, my contractor payments, tax forms to download, and unit counts to submit (WP-413).
- Web: time-off requests to approve or deny, a team calendar with holidays, time-off settings (types, accrual policies, holidays including the federal list), and balances with adjustments on each worker's page (WP-411).
- Pay inputs: commission sales, unit counts (such as images edited), bonuses, reimbursements and adjustments, submitted by staff or workers and approved before payroll (`/pay-inputs`, `/me/pay-inputs`) (WP-405).
- Contractor payments: record what each contractor was paid (ACH, check, card, cash), linked to their approved work logs, with 1099 totals by year that leave out card payments (`/contractor-payments`, `/me/payments`) (WP-407).
- Time off: types (PTO, sick, unpaid), policies with accrual per hour worked, per pay period or as an annual grant, caps and carryover, a balance ledger with adjustments, and holidays including the US federal list (`/time-off/...`, `/holidays`) (WP-401).

## [0.3.0] - 2026-12-07

_Scheduling & time._

### Added
- Pay schedules (weekly, biweekly, semi-monthly, monthly) and generated pay periods with pay dates (`/pay-schedules`) (WP-301).
- Overtime engine: weekly overtime after 40 hours using the FLSA regular rate, so flat per-event pay and bonuses raise the overtime rate, with a plain-language explanation of each calculation (WP-307).
- Timesheets per pay period: submit, approve or reject with comments, bulk approve, and daily and weekly totals with exceptions (WP-306).
- Webhooks: subscribe a URL to events (shift published, timesheet approved, time off approved, …); deliveries are signed with HMAC-SHA256 and retried with backoff (`/webhooks`, owner only) (WP-309).
- Web: weekly schedule with events and shifts, publish drafts, event pages to assign workers (showing conflict warnings), offers to contractors, and approval of shift requests and swaps (WP-311).
- Web: time entries with missed-punch entries, edits and history; timesheets by pay period with bulk approval; contractor work logs to approve; pay schedules and periods; webhooks (owner only) (WP-312).
- Worker portal on the phone: my shifts and the open shift board (claim, request, take, drop, swap), a clock with breaks, my timesheet to submit, and contractor work logs (WP-313).
- Portal API: my shifts and board items carry role, location, time zone and event names; new `GET /me/roles`, `/me/offers`, `/me/drops`, `/me/swap-candidates`, `/shift-drops` and `/goals/{id}/check-ins` (WP-314).
- Worker portal shows role, location and event names, offers to accept, my drops to cancel and a swap picker; the clock lists only my roles; the shift board admin page lists open drops (WP-315).
- Scheduling checks: assigning a worker refuses double-booking, approved time off and child-labor limits (federal rules for ages 14–15, Florida rules for 16–17, no one under 14), and warns about short rest, projected overtime and school days; the warnings come back with the assignment (WP-304).
- Scheduling: events (a wedding, a shoot) with shifts by role and location, draft and publish, assign workers, and "my shifts" for each worker (`/events`, `/shifts`, `/me/shifts`) (WP-302).
- MCP tools for scheduling and time: events, shifts, publishing, assigning (with conflict warnings), offers, shift requests, time entries, timesheets and work logs (WP-310).
- Shift board: workers claim or request open shifts they're qualified for, drop shifts (up to 2 hours before), propose swaps for manager approval, and contractors accept or decline gig offers (`/me/board`, `/shift-requests`, `/shift-swaps`) (WP-303).
- Time clock: clock in and out, paid and unpaid breaks, missed-punch entries and edits that need a reason and keep their history, and flags for missed punches, long shifts and early or late clock-ins against the schedule (`/me/clock`, `/time-entries`) (WP-305).
- Contractor work logs: contractors log work (hours or a quantity such as images edited) for approval before payment (`/work-logs`) (WP-308).

## [0.2.0] - 2026-12-07

_Offers & onboarding._

### Added
- Rules tables for federal, Florida and Georgia: minimum wage by date (Florida $15.00 from Sept 30, 2026), new-hire report deadlines, E-Verify thresholds, I-9 deadlines and onboarding requirements per worker type and state, each with its source (`GET /rules/...`, WP-201).
- Compensation agreements: versioned pay terms per worker with one or more pay lines (hourly, per event, per shift, daily, salary, project fee, per unit such as "$0.50 per image", or commission as a percentage of booked or collected revenue with an optional draw). Warnings for pay below minimum wage, per-event pay without overtime handling, and salary for contractors (WP-205).
- Notifications: in-app notifications per user (`/notifications`) and an email outbox delivered every 30 seconds. `HRMS_MAIL` chooses the delivery mode: `log` (the default), `file:/dir` (writes .eml files), or an `smtp://`/`smtps://` URL. Failed emails retry up to 5 times, and admins can see and retry them (`/email-outbox`) (WP-202).
- E-signature records: consent, typed name, timestamp, IP, browser and a SHA-256 hash of the exact document, with a printable certificate (WP-204).
- Document store: upload files per worker or for the company (offer letters, I-9, tax forms, certificates, policies), encrypted at rest, with confidential categories only owners and HR admins can see, expiry dates and an "expiring soon" list (`/documents`) (WP-206).
- Bulk import of workers from CSV with a dry run, per-row errors, duplicate detection, saved column mappings and a built-in profile for a Patriot employee export (unverified; check against your own file) (`/imports/workers`) (WP-207).
- Accounts: email invites to set a password, "forgot password" with one-hour reset links, 30-day sign-in sessions, sign-out, expiring API tokens, and sign-in lockout after repeated failures (5 per email or 20 per address in 15 minutes) (WP-203).
- Onboarding checklists generated per worker type and state (W-4/G-4 or W-9, I-9 sections 1 and 2 with their deadlines, direct deposit, emergency contact, policy acknowledgements, state new-hire report, E-Verify where required), with built-in forms whose answers are encrypted, reminders for overdue tasks, and a new-hire report CSV (WP-211).
- Policies: versioned handbook policies per worker type, published to workers who acknowledge them (with an e-signature when required); acknowledgement status per policy (WP-212).
- Web: notifications, users with invites, pending agent actions to approve or reject, CSV import with a check before importing, documents (upload, download, archive, expiring soon), and compensation agreements with pay lines and warnings on the worker page (WP-214).
- Web: templates with merge fields and preview, offers (draft, live pay check, send, void, signed letter), onboarding checklists on the worker page and an open-checklists list, and policies with publish and acknowledgement status (WP-215).
- Worker portal: public offer review and signing, invite and password reset pages, my home, my onboarding (forms, uploads, tax ID), my policies to acknowledge and sign, and my documents (WP-216).
- MCP tools for v0.2: rules, notifications, agreements and pay-term checks, templates, offers, onboarding, policies, documents, pending actions, personnel actions and a dry-run-only worker import; calls the API queues for a person come back marked "Pending human approval" (WP-213).
- Offers: draft an offer from a template with pay terms and custom clauses, send it (an agent's send waits for a person's approval), and the candidate reviews it at a private link and accepts with a typed-name e-signature or declines. Accepting creates the worker, the signed letter, the compensation agreement, the hire (effective on the start date), the onboarding checklist and an account invite in one step. Offers can be voided and expire (WP-210).
- Pending agent actions: when an AI agent approves a personnel action, the approval waits as a pending action (HTTP 202) until a person with the right permission approves or rejects it (`/pending-actions`). Approvers are notified (WP-208).
- Document templates with merge fields (worker name, role, pay, start date, …), a W-2 offer letter and a 1099 contractor agreement to start from, and a preview (`/templates`) (WP-209).

## [0.1.1] - 2026-12-07

_Trial hardening._

### Added
- **v0.1 trial findings** (`docs/engineering/findings/2026-12-v0.1-trial.md`) and a v0.1.1 hardening section in the backlog (WP-110 to WP-116).
- Web UI for personnel actions: a list to approve, reject or cancel, plus history and a "Request a change" form on each worker's page that only shows the fields that action type may change (WP-115).
- Edit forms for job roles, departments, legal employers and work locations (WP-115).

### Changed
- Dependencies: argon2 0.6 (password hashing) and chacha20poly1305 0.11 (field encryption). Existing password hashes and encrypted fields still work; tests now check data written by v0.1.0.
- For contractors, the web UI calls the legal employer the "Contracting entity" (WP-115).
- New workers always start as candidates; a `hire` personnel action makes them active (WP-112).
- Each personnel action type may only change its own fields (a pay change can't terminate someone), and actions check the worker's current status (no terminating a candidate, no rehiring an active worker) when requested, approved and applied (WP-112).
- Approving a future-dated action runs the same checks the change will face on its date (WP-112).
- Approved actions that haven't taken effect yet can be cancelled by an approver. An action that can no longer apply on its date ends as `failed` with the reason, instead of retrying every hour (WP-112).
- Employees can read their own personnel action history (WP-112).
- Editing a worker's custom fields changes only the fields you send; deactivated fields keep their values (WP-113).
- Sensitive data is updated field by field (`PATCH /workers/{id}/sensitive`; `PUT` now merges too), so updating a bank account can't erase an SSN (WP-113).
- Transfers and new records refuse inactive employers, locations and departments, a location from another employer, a terminated manager, and reporting cycles (WP-113).

### Fixed
- Input checks: unknown fields in request bodies are rejected; optional text is trimmed and blank becomes empty; control characters, impossible dates (before 1900 or after 2100), malformed emails and links, and amounts over $1,000,000 are refused; a custom field can't reuse a built-in field's name (WP-114a).
- Errors: bad ids and query values return the standard JSON 422; duplicate names (ignoring case and accents' letter case) return 409 with a plain message instead of a database error; legal employers can't share a name or an active EIN; token names are 1–100 characters (WP-114b).
- `GET /workers`, `/personnel-actions` and `/audit` take `limit` and `offset` and return the total in `X-Total-Count` (WP-114b).
- Departments: sending `null` now clears the parent or code, and a department can't be active under an inactive parent (WP-113).
- `POST /personnel-actions/{id}/approve` accepts an empty body (WP-112).
- Parallel writes no longer fail with "database is locked" (HTTP 500). Writers now wait for each other, and a test runs 16 writers at once (WP-110).
- `hrms init` refuses a data directory that already holds an organization (WP-111).
- CI: the changelog check now re-runs when a PR is labeled or unlabeled and reads labels live, so adding `skip-changelog` (and re-running) clears it. The `dependencies` and `skip-changelog` labels Dependabot applies now exist in the repository.

### Security
- Agent tokens can no longer read or write sensitive data (TIN, date of birth, bank), create tokens, or create users, even for their own worker record (WP-111).
- A user can only be linked to an existing worker in the same organization, and only one user per worker. Emails are unique across organizations, and login ignores case (WP-111).

## [0.1.0] - 2026-12-05

First working foundation: company setup, people records, employment history, audit log, an MCP server for AI agents, and a web UI. Runs locally (`hrms serve`) on SQLite.

### Added
- **Product documents:** PRD v0.3 (`docs/PRD.md`) and the HR coverage review (`docs/HR-COVERAGE.md`).
- **Platform (WP-000):** Rust workspace (`hrms-core`, `hrms-store`, `hrms-api`, `hrms-mcp`, `hrms` binary), SQLite with migrations, users with email/password sign-in, API tokens marked `user` or `agent`, eight built-in access roles with a permission table, the audit log, and field-level encryption (XChaCha20-Poly1305) with a local key file.
- **Organization setup (WP-000):** legal employers (EIN, address) and work locations (state, time zone).
- **Job roles (WP-101):** pay basis, default rate, worker eligibility, workers' comp code, EEO-1 category, FLSA exempt eligibility.
- **Departments (WP-102):** nested departments with cycle prevention and sibling-name uniqueness.
- **Workers (WP-103):** W-2 employees and 1099 contractors with type-specific rules, self-service access to one's own record, and encrypted sensitive data (SSN/EIN, date of birth, bank details) whose reads and writes are audited with masked values.
- **Personnel actions (WP-104):** request → approve/reject/cancel → apply for hire, rehire, termination, transfer, leave, type change and more; future-dated actions apply automatically (hourly check); worker history endpoint.
- **Custom fields (WP-105):** admin-defined fields (text, number, date, select, link, boolean) on workers, validated on save.
- **MCP server (WP-106):** `hrms mcp` over stdio with 17 tools, acting with the permissions of its token; sensitive data is not exposed.
- **Web UI (WP-000, WP-107):** sign-in, legal employers, work locations, job roles, departments, workers with detail page and reveal-on-demand sensitive panel, custom fields, audit log.
- **Agent factory:** engineering guide, backlog, work-package specs, and `hrms-builder` / `hrms-reviewer` agent definitions.
- Version tracking: this changelog, the release policy, `GET /api/v1/version`, the version in the web UI, and `scripts/check-version.sh`.
- CI on every pull request (format, lint, tests, minimum Rust version, web build, version and changelog checks, dependency audit).
- Automatic releases: when a new version reaches `main`, it is tagged and published on GitHub with downloads for Linux, macOS and Windows.
- Pull request and issue templates; weekly Dependabot updates.

### Changed
- Minimum supported Rust version is 1.94.

### Fixed
- PATCH requests can clear optional fields with `null` (WP-108).

[Unreleased]: https://github.com/michaeltkuo/open-hrms/compare/v0.5.0...HEAD
[0.5.0]: https://github.com/michaeltkuo/open-hrms/compare/v0.1.0...v0.5.0
[0.4.0]: https://github.com/michaeltkuo/open-hrms/compare/v0.1.0...v0.5.0
[0.3.0]: https://github.com/michaeltkuo/open-hrms/compare/v0.1.0...v0.5.0
[0.2.0]: https://github.com/michaeltkuo/open-hrms/compare/v0.1.0...v0.5.0
[0.1.1]: https://github.com/michaeltkuo/open-hrms/compare/v0.1.0...v0.5.0
[0.1.0]: https://github.com/michaeltkuo/open-hrms/releases/tag/v0.1.0
