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
| WP-114 ([a](work-packages/WP-114a-input-validation.md), [b](work-packages/WP-114b-errors-pagination.md)) | Validation and errors: `deny_unknown_fields` on all inputs, one JSON error shape (no SQL text), the F12 gaps, pagination on `/workers`, `/personnel-actions`, `/audit` | F12–F14, F16 | — | 3 | 112, 113 | ⬜ |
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
| [WP-202](work-packages/WP-202-notifications.md) | Notifications + email delivery | A | 200 | ⬜ |
| [WP-203](work-packages/WP-203-accounts.md) | Accounts: invites, reset, sessions, rate limit, logout | A | 200, 114b | ⬜ |
| [WP-204](work-packages/WP-204-signatures.md) | E-signature records | A | 200 | ✅ |
| [WP-205](work-packages/WP-205-agreements.md) | Compensation agreements (incl. per-unit, commission) | A | 200 | ⬜ |
| [WP-206](work-packages/WP-206-documents.md) | Document store, confidential files | B | 204 | ⬜ |
| [WP-207](work-packages/WP-207-import.md) | Bulk CSV import (Patriot profile) | B | 200 | ⬜ |
| [WP-208](work-packages/WP-208-pending-actions.md) | Pending agent actions | B | 202 | ⬜ |
| [WP-209](work-packages/WP-209-templates.md) | Templates + merge renderer | B | 204 | ⬜ |
| [WP-212](work-packages/WP-212-policies.md) | Policies + acknowledgements | C | 204, 209 | ⬜ |
| [WP-211](work-packages/WP-211-onboarding.md) | Onboarding checklists + forms | C | 201, 206 | ⬜ |
| [WP-210](work-packages/WP-210-offers.md) | Offers end to end | D | 203–209, 211 | ⬜ |
| [WP-213](work-packages/WP-213-mcp-v02.md) | MCP tools for v0.2 | E | 210–212 | ⬜ |
| [WP-214](work-packages/WP-214-web-admin-v02.md) | Web: notifications, users, pending, import, documents, agreements | E | 202–208 | ⬜ |
| [WP-215](work-packages/WP-215-web-offers-onboarding.md) | Web: templates, offers, onboarding, policies | E | 209–212 | ⬜ |
| [WP-216](work-packages/WP-216-worker-portal.md) | Web: worker portal + public offer/invite/reset pages | E | 203, 210–212 | ⬜ |
| WP-217 | Integration: hourly loop also expires offers and sends onboarding reminders; end-to-end smoke test (offer → accept → onboard) | F | all | ⬜ |

### Deferred from the trial (not in v0.1.1)
- A work location under an inactive legal employer can't be edited at all, not even deactivated (WP-113 check is too broad).
- Employees may edit only custom fields marked employee-editable (F16): add with the v0.2 portal or v0.5 permissions.
- Investigator role has no access until HR cases (v0.5).
- Manager scoping to their own reports (PLT-2, v0.5).

## v0.3+
See PRD §11.
