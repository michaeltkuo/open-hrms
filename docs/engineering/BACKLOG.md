# Backlog

Work packages derived from the [PRD](../PRD.md). Status: ⬜ todo · 🟦 in progress · ✅ merged.
Packages in the same wave touch disjoint files and run in parallel.

## v0.1 Foundation

| WP | Title | Wave | Depends on | Status |
|---|---|---|---|---|
| WP-000 | Skeleton + reference slice (employers, locations, users, tokens, audit, crypto, web shell) | 0 | — | ✅ |
| [WP-101](work-packages/WP-101-job-roles.md) | Job roles | 1 | 000 | ✅ |
| [WP-102](work-packages/WP-102-departments.md) | Departments | 1 | 000 | ✅ |
| [WP-103](work-packages/WP-103-workers.md) | Workers + sensitive data | 1 | 000 | ✅ |
| [WP-105](work-packages/WP-105-custom-fields.md) | Custom field definitions | 1 | 000 | ✅ |
| [WP-106](work-packages/WP-106-mcp-server.md) | MCP server | 1 | 000 | ✅ |
| [WP-104](work-packages/WP-104-personnel-actions.md) | Personnel actions | 2 | 103 | ✅ |
| [WP-107](work-packages/WP-107-web-ui-people.md) | Web UI for people setup | 2 | 101–105 | ✅ |
| WP-108 | Integration: department + custom-field checks on workers, hourly `apply_due_actions`, null-clearing PATCH, MCP tools verified against real API, end-to-end smoke test | 3 | 101–107 | ✅ |
| WP-109 | Tauri desktop shell wrapping `hrms serve` | 3 | — | ⬜ (needs a machine with WebKitGTK / macOS) |

### v0.1 follow-ups (small, unscheduled)
- `workers.rs` duplicates the address validator; switch to `hrms_core::organization::validate_address` (now public).
- `POST /personnel-actions/{id}/approve` requires a JSON body (`{}`); accept an empty body.
- `apply_due_actions` uses the UTC date; use each work location's time zone.
- ~~Web UI for personnel actions~~ → moved to WP-115.
- `WorkLocation` PATCH has no nullable fields today; keep `double_option` in mind when adding some.

## v0.1.1 Hardening (from the December 2026 trial)

Findings and repro steps: [findings/2026-12-v0.1-trial.md](findings/2026-12-v0.1-trial.md) (F1–F16).
Do these before real people's data goes in. WP-110 and WP-111 come first.

| WP | Title | Findings | PRD link | Wave | Depends on | Status |
|---|---|---|---|---|---|---|
| WP-110 | SQLite write concurrency: `busy_timeout`, `BEGIN IMMEDIATE` for write transactions, concurrency test (2–16 parallel writers, zero 500s) | F1 | PLT-3 | 1 | — | ✅ |
| [WP-111](work-packages/WP-111-agent-guards.md) | Agent tokens enforced in core: no sensitive reads, can't mint `user` tokens or create users; `POST /users` checks worker exists and one user per worker | F2, F3 | PPL-6, §7 human approval | 1 | — | ✅ |
| [WP-112](work-packages/WP-112-worker-lifecycle.md) | Worker lifecycle integrity: create as `candidate` only (UI and API); allow-list of changes per action type; state preconditions (hire/rehire/terminate/leave); manager cycle check; full rules at approval; cancel/revoke approved-but-unapplied actions; a new action supersedes stale future ones | F4, F5, F6 | PPL-8, PPL-9, WP-104 | 2 | 110 | ✅ |
| [WP-113](work-packages/WP-113-safe-updates.md) | Safe partial updates: merge custom_fields (explicit null deletes), keep values of deactivated fields, explicit sensitive-field PATCH, `double_option` on `UpdateDepartment`, reject inactive or other-employer references | F7–F10 | ORG-3, ORG-5, PPL-6 | 2 | 110 | ✅ |
| WP-114 ([a](work-packages/WP-114a-input-validation.md), [b](work-packages/WP-114b-errors-pagination.md)) | Validation and errors: `deny_unknown_fields` on all inputs, one JSON error shape (no SQL text), the F12 gaps, pagination on `/workers`, `/personnel-actions`, `/audit` | F12–F14, F16 | — | 3 | 112, 113 | ✅ |
| [WP-115](work-packages/WP-115-web-hardening.md) | Web UI: personnel actions (request / approve / reject / cancel / history on the worker page), edit forms for roles, departments, employers and locations, "Contracting entity" label for contractors, check the Locations form reset | F15 | PPL-8, ROL-1, ORG-1–3 | 3 | 112 | ✅ |
| WP-116 | `hrms init` refuses an initialized data dir; login email unique (or org-scoped login) | F11 | — | 1 | — | merged into WP-111 |

## v0.2 Offers & onboarding

Design shared by every v0.2 WP: [v0.2-design.md](v0.2-design.md) (module map, migration numbers, permissions,
pending agent actions, public links). The scaffold (permissions, all v0.2 migrations 0009–0019, module stubs,
`notify`, `ClientInfo`, `insert_action_in_tx`, `Store.files_dir`) is done by the orchestrator first.

| WP | Title | Wave | Depends on | Status |
|---|---|---|---|---|
| WP-200 | Scaffold: Rust + web routes/nav/stub pages, public routes outside sign-in | 0 | v0.1.1 | ✅ |
| [WP-201](work-packages/WP-201-rules.md) | Rules tables: federal, FL, GA | A | 200 | ✅ |
| [WP-202](work-packages/WP-202-notifications.md) | Notifications + email delivery | A | 200 | ✅ |
| [WP-203](work-packages/WP-203-accounts.md) | Accounts: invites, reset, sessions, rate limit, logout | A | 200, 114b | ✅ |
| [WP-204](work-packages/WP-204-signatures.md) | E-signature records | A | 200 | ✅ |
| [WP-205](work-packages/WP-205-agreements.md) | Compensation agreements (incl. per-unit, commission) | A | 200 | ✅ |
| [WP-206](work-packages/WP-206-documents.md) | Document store, confidential files | B | 204 | ✅ |
| [WP-207](work-packages/WP-207-import.md) | Bulk CSV import (Patriot profile) | B | 200 | ✅ |
| [WP-208](work-packages/WP-208-pending-actions.md) | Pending agent actions | B | 202 | ✅ |
| [WP-209](work-packages/WP-209-templates.md) | Templates + merge renderer | B | 204 | ✅ |
| [WP-212](work-packages/WP-212-policies.md) | Policies + acknowledgements | C | 204, 209 | ✅ |
| [WP-211](work-packages/WP-211-onboarding.md) | Onboarding checklists + forms | C | 201, 206 | ✅ |
| [WP-210](work-packages/WP-210-offers.md) | Offers end to end | D | 203–209, 211 | ✅ |
| [WP-213](work-packages/WP-213-mcp-v02.md) | MCP tools for v0.2 | E | 210–212 | ✅ |
| [WP-214](work-packages/WP-214-web-admin-v02.md) | Web: notifications, users, pending, import, documents, agreements | E | 202–208 | ✅ |
| [WP-215](work-packages/WP-215-web-offers-onboarding.md) | Web: templates, offers, onboarding, policies | E | 209–212 | ✅ |
| [WP-216](work-packages/WP-216-worker-portal.md) | Web: worker portal + public offer/invite/reset pages | E | 203, 210–212 | ✅ |
| [WP-217](work-packages/WP-217-integration.md) | Integration: hourly loop also expires offers and sends onboarding reminders; end-to-end smoke test (offer → accept → onboard) | F | all | ✅ |

### Deferred from the trial (not in v0.1.1)
- A work location under an inactive legal employer can't be edited at all, not even deactivated (WP-113 check is too broad).
- Employees may edit only custom fields marked employee-editable (F16): add with the v0.2 portal or v0.5 permissions.
- Job roles' pay basis lacks `per_unit` and `commission` (agreements have them), so the events-studio starter kit's Editor role uses project_fee. Add both bases to roles (found by WP-508).
- HR cases: investigators can't upload evidence themselves (needs DocumentsWrite + ConfidentialAccess); offboarding can't be cancelled; approved future time off isn't reversed at offboarding.
- Time-off denial and timesheet approval don't notify the worker; self-approval of one's own timesheet isn't blocked (WP-306, WP-402).
- HR case and training attachments show without a download link (an anchor can't send the bearer token) (WP-511).
- Workers can't report a concern anonymously (`NewSelfCase` has no anonymous flag) (WP-513).
- Year-to-date earnings report counts pay runs only, not contractor payments recorded outside runs (WP-506). Duplicate `TrainingItemStanding`, `CurrentUser`, `ShiftSwap`, `OnboardingTask` and `OnboardingChecklist` declarations in web `lib/types.ts` (they merge; clean up).
- A scoped manager still sees the names of out-of-scope assignees on shifts they can see (WP-509).

## v0.3–v0.5 (built in parallel)

Design: [v0.3-v0.5-design.md](v0.3-v0.5-design.md). Work packages start as soon as their dependencies are merged.

### v0.3 Scheduling & time

| WP | Title | Depends on | Status |
|---|---|---|---|
| WP-300 | Scaffold: design, permissions, stubs, time helpers, webhook emit | — | ✅ |
| [WP-301](work-packages/WP-301-pay-periods.md) | Pay schedules + periods | — | ✅ |
| [WP-302](work-packages/WP-302-scheduling.md) | Events, shifts, assignments | — | ✅ |
| [WP-303](work-packages/WP-303-shift-board.md) | Shift board: claim, request, drop, swap, contractor gig offers | 302 | ✅ |
| [WP-304](work-packages/WP-304-conflicts.md) | Conflict + minor-worker checks | 302 | ✅ |
| [WP-305](work-packages/WP-305-time-entries.md) | Time clock + entries | — | ✅ |
| [WP-306](work-packages/WP-306-timesheets.md) | Timesheets per pay period | 301, 305 | ✅ |
| [WP-307](work-packages/WP-307-overtime.md) | Overtime + regular-rate engine (pure) | — | ✅ |
| [WP-308](work-packages/WP-308-work-logs.md) | Contractor work logs | — | ✅ |
| [WP-309](work-packages/WP-309-webhooks.md) | Webhooks: subscriptions + signed delivery | 300 | ✅ |
| [WP-310](work-packages/WP-310-mcp-v03.md) | MCP tools v0.3 | 301–309 | ✅ |
| [WP-311](work-packages/WP-311-schedule.md) | Web: scheduling + shift board | 302–304 | ✅ |
| [WP-312](work-packages/WP-312-time.md) | Web: time, timesheets, work logs, pay schedules, webhooks | 301, 305–309 | ✅ |
| [WP-313](work-packages/WP-313-portal-v03.md) | Portal: my shifts, board, clock, work logs | 302–308 | ✅ |
| [WP-314](work-packages/WP-314-portal-api-gaps.md) | API gaps for the portal and admin pages: names on my shifts, my roles, offers, drops, swap candidates, goal check-ins | 302–313 | ✅ |
| [WP-315](work-packages/WP-315-portal-wiring.md) | Portal and shift-board pages use the WP-314 endpoints | 311, 313, 314 | ✅ |

### v0.4 Pay & year-end

| WP | Title | Depends on | Status |
|---|---|---|---|
| [WP-401](work-packages/WP-401-time-off.md) | Time off: types, policies, holidays, balances, accrual | — | ✅ |
| [WP-402](work-packages/WP-402-time-off-requests.md) | Time-off requests + approvals | 401 | ✅ |
| [WP-403](work-packages/WP-403-pay-calc.md) | Pay calculation engine (pure) | 307 | ✅ |
| [WP-404](work-packages/WP-404-pay-runs.md) | Pay runs: build, review, lock, retro | 301, 306, 308, 403, 405 | ✅ |
| [WP-405](work-packages/WP-405-pay-inputs.md) | Pay inputs: commission sales, units, extras | — | ✅ |
| [WP-406](work-packages/WP-406-exports.md) | Export profiles + pay-entry worksheet | 404 | ✅ |
| [WP-407](work-packages/WP-407-contractor-payments.md) | Contractor payments | — | ✅ |
| [WP-408](work-packages/WP-408-year-end.md) | Year-end center + 1099-NEC export | 404, 407 | ✅ |
| [WP-409](work-packages/WP-409-mcp-v04.md) | MCP tools v0.4 | 401–408 | ✅ |
| [WP-411](work-packages/WP-411-time-off.md) | Web: time off | 401, 402 | ✅ |
| [WP-412](work-packages/WP-412-pay.md) | Web: pay runs, inputs, exports, contractor payments, year-end | 404–408 | ✅ |
| [WP-413](work-packages/WP-413-portal-v04.md) | Portal: time off, pay and tax documents | 401–408 | ✅ |

### v0.5 People management

| WP | Title | Depends on | Status |
|---|---|---|---|
| [WP-501](work-packages/WP-501-feedback.md) | Feedback, 1:1s, goals | — | ✅ |
| [WP-502](work-packages/WP-502-corrective.md) | Corrective actions / PIPs | — | ✅ |
| [WP-503](work-packages/WP-503-cases.md) | HR cases | — | ✅ |
| [WP-504](work-packages/WP-504-training.md) | Training + certifications | — | ✅ |
| [WP-505](work-packages/WP-505-offboarding.md) | Offboarding | — | ✅ |
| [WP-506](work-packages/WP-506-reports.md) | Reports + audit export | 404 | ✅ |
| [WP-507](work-packages/WP-507-compliance.md) | Compliance dashboard | 211, 504 | ✅ |
| [WP-508](work-packages/WP-508-terminology.md) | Terminology + starter kits | — | ✅ |
| [WP-509](work-packages/WP-509-scopes.md) | Scoped permissions (PLT-2) | last | ✅ |
| [WP-510](work-packages/WP-510-mcp-v05.md) | MCP tools v0.5 | 501–508 | ✅ |
| [WP-511](work-packages/WP-511-people.md) | Web: people management | 501–505 | ✅ |
| [WP-512](work-packages/WP-512-reports.md) | Web: reports, compliance, terminology | 506–508 | ✅ |
| [WP-513](work-packages/WP-513-portal-v05.md) | Portal: feedback, goals, training, cases, offboarding | 501–505 | ✅ |
| [WP-514](work-packages/WP-514-people-api-gaps.md) | API gaps for the people pages: case parties, case assignees, worker training items; wire them in | 511, 513 | ✅ |
| [WP-515](work-packages/WP-515-hardening.md) | Hardening: role pay bases, location deactivation, notifications, no self-approval, cancel offboarding, time off at offboarding, web type cleanup | 509 | ⬜ |
