# Open HRMS: Product Requirements Document

**Status:** Draft v0.1 · **Last updated:** 2026-12-05 · **License:** MIT

---

## 1. Summary

Open HRMS is a small, open-source HR system for organizations with an hourly and
event-driven workforce: people who work shifts, fill different roles on different
days, and mix W-2 employees with 1099 contractors.

It covers the minimum a small employer needs: worker records, roles and pay rates,
time tracking, shift scheduling, payroll preparation, feedback, and year-end tax
documents. It is built to be extended: every capability is exposed through a typed
API and an **MCP server**, so AI agents and other tools can read and act on HR data
under the same permissions as a human user.

The core is industry-neutral. Industry-specific behavior (for example, a wedding
photography studio) lives in **vertical packs** built on top of the core, either as
plugins or as forks.

### 1.1 Goals

1. Ship a usable core for a team of 2–50 people that handles the weekly loop:
   *schedule → work → clock time → approve → export pay*.
2. Model the real situation where one person works several roles at different rates.
3. Make scheduling self-service: an open shift board where people pick up, drop and
   swap shifts.
4. Keep it simple to run: one container plus Postgres.
5. Be agent-ready from day one: a first-party MCP server, webhooks and a public API.

### 1.2 Non-goals (for v1)

- **Calculating payroll taxes or filing with the IRS or states.** Tax withholding,
  filings and payments are regulated, change every year and carry penalties. v1
  calculates **gross pay** and hands it to a payroll provider (Gusto, Check, ADP,
  QuickBooks Payroll, or a CSV for an accountant). See §6.6.
- Benefits administration, 401(k), health plans.
- Applicant tracking and recruiting.
- Full performance-review cycles with calibration (v1 keeps lightweight feedback).
- Countries other than the US (the data model will not block it).

---

## 2. Background and market

Existing open-source HR systems are broad but heavy, and none is built around
role-based pay plus a shift marketplace:

| Project | Strengths | Gaps for this use case |
|---|---|---|
| **OrangeHRM** (PHP) | Mature, large install base, leave and performance | Dated UX; time and scheduling are weak; no multi-rate roles |
| **Frappe HR / ERPNext** (Python) | Full HR + payroll, very configurable | Large ERP; steep learning curve; heavy to customize |
| **Odoo HR** (Python) | Polished modules, planning app | Open-core; best parts are paid; ERP-sized |
| **Horilla** (Django) | Modern, recruiting through payroll | Payroll is India-centric; no shift marketplace |
| **IceHrm** | Simple, time and attendance | Small community; open-core |
| **UKG / Deputy / When I Work / Homebase** (commercial) | Excellent scheduling and time | Closed, per-seat pricing, limited extensibility |

**Positioning:** "When I Work + a light UKG, open source and agent-native." Small and
opinionated about the hourly and event workforce, with an extension layer instead
of ERP-style configuration screens.

*(Competitor details are from general knowledge and should be checked before any
public positioning.)*

---

## 3. Users and personas

| Persona | Description | Core needs |
|---|---|---|
| **Owner / Admin** | Runs the business, may also work shifts | Set up roles and rates, see labor cost, approve pay, run year-end |
| **Manager / Lead** | Plans events and shifts, approves time | Build schedules, fill gaps fast, approve timesheets, give feedback |
| **Employee (W-2)** | Hourly or salaried staff | See schedule, claim and swap shifts, clock in and out, see pay stubs and W-2 |
| **Contractor (1099)** | Independent professional, per-gig | Accept gigs, submit hours or invoices, see payments and 1099 |
| **Accountant / Payroll provider** | External | Clean pay-period export; year-end totals |
| **AI agent (via MCP)** | Acts for one of the above | Same permissions as the user it acts for, fully audited |

### Example: the photography studio (first vertical)

- A wedding is an **event** with several **shifts**: lead photographer, second
  shooter, assistant, videographer, editor (post-production).
- Ana works as a *second shooter* at $35/hr on Saturday and as an *editor* at $25/hr
  on Tuesday. Both appear on one timesheet with the right rates.
- An open "second shooter, Oct 12" shift is posted to the board; eligible staff can
  claim it. Ben can't make his shift and offers it for a swap.
- Some shooters are 1099 contractors paid a flat fee per wedding; others are part-time
  W-2 employees paid hourly.

---

## 4. Product principles

1. **Small core, open edges.** Core handles what every employer needs. Everything
   else is an extension, API client or MCP tool.
2. **Role is the unit of pay.** Pay is attached to *what you're doing*, not only to
   *who you are*.
3. **Compliance-aware, not compliance-claiming.** Flag risks (overtime, worker
   classification, missing documents) and leave filing to licensed providers.
4. **Everything is an event.** Every state change emits an audit-log entry and a
   webhook, which makes automation and agents safe and observable.
5. **Mobile-first for workers, desktop-first for admins.**
6. **Self-host in one command**, with a hosted option later.

---

## 5. Scope at a glance

| Module | MVP (v0.1–0.3) | Later |
|---|---|---|
| People & organization | ✅ | Org chart, custom fields UI |
| Roles & pay classifications | ✅ | Pay grades / bands, rate history reports |
| Time & attendance | ✅ | Geofencing, kiosk mode, photo clock-in |
| Scheduling & shift board | ✅ | Auto-fill suggestions, availability-based AI scheduling |
| Payroll preparation & export | ✅ (gross pay + export) | Provider integrations (Gusto, Check) |
| Contractors & payments | ✅ | Invoice upload, contractor portal polish |
| Feedback & development | ✅ (lightweight) | Review cycles, goals/OKRs |
| Documents & tax forms | ✅ (storage + 1099-NEC data) | e-sign, W-2 via provider |
| Time off (PTO) | — | v0.4 |
| Onboarding checklists | Basic | Templates per role |
| MCP server, API, webhooks | ✅ | Plugin marketplace |
| Notifications (email, push, SMS) | Email | Push, SMS |

---

## 6. Functional requirements

Priority: **P0** = MVP blocker, **P1** = MVP if possible, **P2** = later.

### 6.1 People and organization

| ID | Requirement | Pri |
|---|---|---|
| PPL-1 | Create, edit and deactivate a **worker** with name, contact, start/end date, status | P0 |
| PPL-2 | Each worker has a **worker type**: `employee` (W-2) or `contractor` (1099). Type drives which pay, tax and document features apply | P0 |
| PPL-3 | Employees have an **FLSA status**: `non_exempt` (overtime eligible) or `exempt` | P0 |
| PPL-4 | Locations and departments (simple, flat lists) | P1 |
| PPL-5 | Manager assignment (who approves this person's time) | P0 |
| PPL-6 | Sensitive fields (SSN/TIN, bank details, DOB) are encrypted at rest and visible only with an explicit permission; access is logged | P0 |
| PPL-7 | Custom fields defined per organization (text, number, date, select) | P1 |
| PPL-8 | Emergency contacts | P2 |

### 6.2 Roles and pay classifications

The central idea: a **Role** is a kind of work ("Second Shooter", "Editor", "Cashier").
A worker is **qualified** for one or more roles, each with a **pay rate**.

| ID | Requirement | Pri |
|---|---|---|
| PAY-1 | Define **roles** with name, description, default pay type and default rate | P0 |
| PAY-2 | Pay types: `hourly`, `flat_per_shift` (per-gig fee), `salary` | P0 |
| PAY-3 | Assign a worker to roles, with an optional **rate override** per worker per role | P0 |
| PAY-4 | Rates are **effective-dated** (history kept; a raise on Mar 1 doesn't change February's pay) | P0 |
| PAY-5 | Optional **pay grades**: named bands (e.g. Grade 2: $22–$30) that roles map to, with warnings when a rate is outside the band | P1 |
| PAY-6 | **Premiums / differentials**: extra amounts by rule (e.g. +$5/hr on holidays, travel stipend, mileage) | P1 |
| PAY-7 | Rate resolution order: shift override → worker-role override → role default → grade minimum | P0 |

### 6.3 Time and attendance

| ID | Requirement | Pri |
|---|---|---|
| TIME-1 | Clock in / clock out from web and mobile; each entry is tied to a **role** (and to a shift if scheduled) | P0 |
| TIME-2 | Break tracking (start/end, paid or unpaid) | P0 |
| TIME-3 | Workers can add **manual entries** and edit their own entries before submission; every edit keeps the original and a reason | P0 |
| TIME-4 | **Timesheets** per pay period: draft → submitted → approved → locked (exported) | P0 |
| TIME-5 | Manager approval with comments; bulk approve | P0 |
| TIME-6 | **Exceptions** flagged: missed clock-out, clock-in far from shift start, over-scheduled hours, overlapping entries | P0 |
| TIME-7 | **Overtime rules** engine: weekly >40h (federal), plus configurable daily rules (e.g. California >8h/day, >12h double time) | P0 |
| TIME-8 | Overtime for workers with several rates uses the **weighted-average regular rate** (FLSA requirement) | P0 |
| TIME-9 | Rounding rules (none, 5, 6, 15 minutes; must be neutral) | P1 |
| TIME-10 | Meal and rest break rules with warnings (state-configurable) | P1 |
| TIME-11 | Kiosk / shared-device clock-in with PIN | P2 |
| TIME-12 | Optional geofence or GPS stamp on clock-in | P2 |

> **Contractors and time:** contractors may log hours for billing, but the product
> should not *require* them to follow schedules or clock in like employees. Strong
> control over how and when someone works is a factor in the IRS and state tests for
> misclassification. See §6.5.

### 6.4 Scheduling and shift board

| ID | Requirement | Pri |
|---|---|---|
| SCH-1 | **Events** (optional container): a named occurrence with date, location, client/notes, e.g. "Smith Wedding" | P0 |
| SCH-2 | **Shifts**: start/end, role, location, optional event, headcount, notes, optional pay override | P0 |
| SCH-3 | Schedule views: week, month, by person, by event; drag to assign | P0 |
| SCH-4 | **Open shift board**: shifts posted as open; qualified workers see and **claim** them | P0 |
| SCH-5 | Claim policy per shift or org: `instant` (first come) or `request` (manager picks among requests) | P0 |
| SCH-6 | **Drop / give away**: a worker offers their shift back to the board; stays theirs until someone else takes it | P0 |
| SCH-7 | **Swap**: two workers trade shifts; optional manager approval | P0 |
| SCH-8 | Eligibility: only workers qualified for the shift's role can see or claim it | P0 |
| SCH-9 | Conflict checks: double-booking, availability, minimum rest between shifts, projected overtime | P0 |
| SCH-10 | **Availability**: workers mark recurring availability and specific unavailable dates | P1 |
| SCH-11 | Publish schedule → notify affected workers; changes after publish notify again | P0 |
| SCH-12 | Shift templates (e.g. "Standard wedding = 1 lead + 1 second + 1 assistant") | P1 |
| SCH-13 | Labor cost preview on the schedule (hours × resolved rate) | P1 |
| SCH-14 | Calendar feed (iCal) per worker | P1 |
| SCH-15 | Contractor gigs: offer → accept / decline (rather than assign) | P0 |

**Shift lifecycle:**

```
draft ──publish──▶ open ──claim──▶ assigned ──clock-in──▶ in_progress ──▶ completed
                     ▲                │
                     └──── drop ──────┘        assigned ◀──swap──▶ assigned
```

### 6.5 Contractors

| ID | Requirement | Pri |
|---|---|---|
| CON-1 | Contractor profile: legal/business name, TIN (encrypted), W-9 on file, payment method | P0 |
| CON-2 | Engagements paid by **flat fee per gig**, hourly, or by invoice | P0 |
| CON-3 | Record **payments** (date, amount, gig/event, method) | P0 |
| CON-4 | Year-to-date totals; flag contractors over the 1099-NEC reporting threshold ($600 through 2025; $2,000 for payments starting 2026 under current law, indexed later: keep it configurable) | P0 |
| CON-5 | **Classification checklist** when adding a contractor (behavioral, financial, relationship questions) with a stored result; a warning, not legal advice | P1 |

### 6.6 Payroll preparation and export

v1 produces **approved, gross pay data** per pay period. Payroll providers handle
taxes, net pay, deposits and filings.

| ID | Requirement | Pri |
|---|---|---|
| PRL-1 | Pay schedules: weekly, biweekly, semi-monthly, monthly | P0 |
| PRL-2 | **Pay run**: gathers approved timesheets and contractor payments for the period, calculates gross pay by role, regular/OT/DT hours, premiums and flat fees | P0 |
| PRL-3 | Review screen with per-person breakdown; lock the pay run when finalized | P0 |
| PRL-4 | Export: generic CSV, plus provider-specific CSV layouts (Gusto first) | P0 |
| PRL-5 | Reimbursements and one-off bonuses as line items | P1 |
| PRL-6 | Import back net pay and tax totals from the provider for records and year-end | P1 |
| PRL-7 | Direct provider API integrations as plugins | P2 |
| PRL-8 | Minimum-wage check against configured federal/state/local floors | P1 |

### 6.7 Feedback and development

| ID | Requirement | Pri |
|---|---|---|
| FBK-1 | **Feedback notes**: manager or peer feedback on a person, optionally tied to an event or shift | P0 |
| FBK-2 | Visibility per note: `private` (manager only), `shared` (with the worker), `hr_only` | P0 |
| FBK-3 | **Conversations**: threaded 1:1 discussions with action items and follow-up dates | P0 |
| FBK-4 | **Development goals**: title, description, target date, status, check-ins | P1 |
| FBK-5 | Worker can request feedback and add self-reflections | P1 |
| FBK-6 | **Documented incidents / corrective actions** with acknowledgement, restricted visibility | P1 |
| FBK-7 | Post-event quick feedback prompts (e.g. after each wedding) | P2 |
| FBK-8 | Review cycles with templates | P2 |

### 6.8 Documents and tax forms

| ID | Requirement | Pri |
|---|---|---|
| DOC-1 | Document storage per worker with type (W-4, W-9, I-9, offer letter, contract, ID), upload date and expiry | P0 |
| DOC-2 | **Required documents** by worker type (employee: W-4, I-9, state withholding; contractor: W-9, agreement); missing documents are flagged | P0 |
| DOC-3 | **Year-end center**: per year, per worker, the W-2 or 1099 on file, its status (draft, filed, sent, corrected) and the totals behind it | P0 |
| DOC-4 | Generate **1099-NEC data** (payer, recipient, box 1 total) as CSV for filing services; W-2 data comes from the payroll provider | P1 |
| DOC-5 | Workers see and download their own tax forms and pay statements | P0 |
| DOC-6 | Retention rules per document type (e.g. I-9: 3 years after hire or 1 year after termination, whichever is later) and purge reminders | P1 |
| DOC-7 | e-signature for offer letters and policies | P2 |

### 6.9 Onboarding (basic)

| ID | Requirement | Pri |
|---|---|---|
| ONB-1 | Invite a worker by email; they set up their own account and profile | P0 |
| ONB-2 | Checklist generated from worker type + roles (documents, training, equipment) | P1 |

### 6.10 Reports

| ID | Requirement | Pri |
|---|---|---|
| RPT-1 | Hours by person / role / event / period | P0 |
| RPT-2 | Labor cost by event and by role (scheduled vs actual) | P0 |
| RPT-3 | Overtime report | P0 |
| RPT-4 | Year-to-date earnings per person (W-2 and 1099 separately) | P0 |
| RPT-5 | Missing documents and expiring documents | P1 |
| RPT-6 | All reports exportable to CSV and available via API/MCP | P0 |

### 6.11 Platform: permissions, audit, notifications

| ID | Requirement | Pri |
|---|---|---|
| PLT-1 | **RBAC** with built-in roles: Owner, Admin, Manager, Employee, Contractor, Accountant (read-only pay) | P0 |
| PLT-2 | Permission scopes: by location or department for managers | P1 |
| PLT-3 | **Audit log** of every create/update/delete, with actor (human or agent), before/after | P0 |
| PLT-4 | Email notifications; per-user preferences | P0 |
| PLT-5 | Multi-organization (one install hosting several companies) | P1 |
| PLT-6 | SSO (Google, Microsoft) and email magic-link login | P1 |
| PLT-7 | 2FA required for Owner/Admin | P1 |

---

## 7. Extensibility: API, MCP and vertical packs

This is the main differentiator and should be designed in from the first commit.

### 7.1 Layers

```
┌──────────────────────────────────────────────────────────┐
│  Web app (admin + worker)       Mobile web / PWA          │
├──────────────────────────────────────────────────────────┤
│  Public API (REST + OpenAPI)  │  MCP server  │  Webhooks  │
├──────────────────────────────────────────────────────────┤
│  Domain services (people, pay, time, schedule, payroll…)  │
│  Rules engine (overtime, eligibility, conflicts)          │
│  Extension hooks                                          │
├──────────────────────────────────────────────────────────┤
│  Postgres  ·  File storage (S3-compatible)  ·  Job queue  │
└──────────────────────────────────────────────────────────┘
```

The web UI uses the same public API as everyone else. If the UI can do it, an agent
can do it.

### 7.2 MCP server

Ships in the core repo. Authenticates as a specific user (OAuth or personal token)
and inherits that user's permissions. Every tool call is written to the audit log
with `actor_type = agent`.

Initial tools (illustrative):

| Tool | Who | Example prompt |
|---|---|---|
| `list_open_shifts` | any | "What shifts can I pick up next month?" |
| `claim_shift` / `drop_shift` / `request_swap` | worker | "Give away my Oct 12 shift." |
| `create_event_with_shifts` | manager | "Set up the Smith wedding on June 6 with the standard crew." |
| `find_coverage` | manager | "Who's qualified and free to second-shoot Saturday?" |
| `get_timesheet` / `approve_timesheets` | manager | "Approve all timesheets with no exceptions." |
| `labor_cost_report` | admin | "What did labor cost on weddings in Q3?" |
| `add_feedback_note` | manager | "Note that Ana handled the family formals really well." |
| `year_end_status` | admin | "Which contractors still need a 1099?" |

Write actions that move money or change pay (approving a pay run, changing a rate)
require **human confirmation** by default: the tool returns a pending action that a
person approves in the UI.

### 7.3 Webhooks and events

Every domain event (`shift.claimed`, `timesheet.approved`, `payrun.locked`,
`worker.created`, …) is published with a signed payload. This enables Zapier/n8n,
Slack notifications, client CRMs (e.g. Dubsado/HoneyBook for studios) and calendar
sync without touching core.

### 7.4 Vertical packs

A **pack** is an installable bundle that adds, without forking core:

- Seed data (roles, shift templates, pay rules)
- Custom fields on events, shifts and workers
- Extra MCP tools and webhook handlers
- UI labels (e.g. call Events "Weddings", call Shifts "Coverage")
- Optional extra screens

**First pack: `pack-photo-studio`**
- Roles: Lead Photographer, Second Shooter, Assistant, Videographer, Editor, Album Designer
- Event fields: couple names, venue, ceremony/reception times, timeline link, client CRM link
- Shift templates: "Full-day wedding", "Elopement", "Engagement session"
- Rules: travel stipend over N miles, overnight per diem, flat fee per wedding for contractors
- Post-production work tracked as shifts with deadlines (e.g. "Edit Smith gallery, due in 6 weeks")
- Integrations: client CRM webhook → create event; gallery delivery → mark editing shift complete

Forking remains possible for anyone who wants a different product, but the goal is
that most customization happens through packs.

---

## 8. Data model (core entities)

```
Organization ─┬─ Location
              ├─ Department
              ├─ PayGrade (min, max)
              ├─ Role (default_pay_type, default_rate, pay_grade_id)
              ├─ PaySchedule
              └─ Worker (type: employee|contractor, flsa_status, manager_id, status)
                   ├─ WorkerRole (role_id, rate_override, effective_from, effective_to)
                   ├─ Availability
                   ├─ Document (type, file, expires_at)
                   ├─ TaxForm (year, form: W-2|1099-NEC, status, totals)
                   ├─ FeedbackNote / Conversation / Goal
                   └─ SensitiveData (encrypted: ssn_tin, bank)

Event (name, starts_at, ends_at, location_id, custom_fields)
  └─ Shift (role_id, starts_at, ends_at, headcount, status, claim_policy, pay_override)
       └─ ShiftAssignment (worker_id, status)
       └─ SwapRequest / DropRequest

TimeEntry (worker_id, role_id, shift_id?, clock_in, clock_out, breaks[], source, edits[])
Timesheet (worker_id, pay_period, status, approved_by)

PayRun (pay_period, status)
  └─ PayLine (worker_id, role_id, kind: regular|ot|dt|flat|premium|bonus|reimbursement,
              hours, rate, amount)
ContractorPayment (worker_id, event_id?, amount, paid_at, method)

AuditLog (actor_id, actor_type: user|agent|system, action, entity, before, after, at)
WebhookSubscription, ApiToken, Pack
```

All money stored as integer cents with a currency code. All times stored in UTC with
the location's time zone kept for pay-day boundaries.

---

## 9. Non-functional requirements

| Area | Requirement |
|---|---|
| **Security** | Field-level encryption for SSN/TIN/bank; TLS; secrets via env; OWASP ASVS L2 as the target; dependency scanning in CI |
| **Privacy** | Data export and deletion per worker (subject to retention rules); minimal PII in logs |
| **Retention** | Payroll records ≥ 3 years, time cards ≥ 2 years (FLSA); configurable longer by state |
| **Performance** | Schedule views for 100 workers × 1 month under 1 s |
| **Availability** | Self-host: single container; hosted: 99.9% target |
| **Accessibility** | WCAG 2.2 AA |
| **i18n** | Strings externalized from day one; currency and time zone per org |
| **Testing** | Pay and overtime calculations covered by table-driven tests with worked examples |
| **Docs** | Self-host guide, API reference (generated), MCP tool reference, pack authoring guide |

---

## 10. Proposed technical approach

A recommendation to start from, open for discussion:

| Choice | Recommendation | Why |
|---|---|---|
| Language | **TypeScript** end to end | One language for API, UI, MCP server and packs; best MCP SDK support; large contributor pool |
| Backend | Node + **Hono** or **NestJS**, OpenAPI-first | Typed routes, generated clients |
| Database | **Postgres** + Drizzle or Prisma | Relational data, row-level security option for multi-tenant |
| Frontend | **Next.js** or React + Vite, Tailwind, shadcn/ui; PWA for workers | Fast to build, good mobile web |
| Jobs | Postgres-backed queue (pg-boss / Graphile Worker) | No extra infrastructure |
| Files | S3-compatible (MinIO for self-host) | Standard |
| Auth | Better-Auth or Lucia-style library; OAuth 2.1 for MCP | Supports SSO, magic links and MCP auth |
| Repo | Monorepo: `apps/web`, `apps/api`, `packages/core`, `packages/mcp`, `packs/*` | Packs live next to core |
| Deploy | Docker Compose for self-host | One command |

Alternative: Python/Django is a reasonable choice if contributors prefer it; the MCP
and plugin story is slightly less smooth.

---

## 11. Roadmap

| Milestone | Scope | Exit criteria |
|---|---|---|
| **v0.1 Foundation** | Repo, auth, orgs, workers, roles + rates, RBAC, audit log, API skeleton, MCP skeleton | Admin can set up a team with roles and rates; an agent can list workers via MCP |
| **v0.2 Schedule & time** | Events, shifts, shift board (claim/drop/swap), clock in/out, timesheets, approvals, overtime engine | A full week can be scheduled, worked and approved |
| **v0.3 Pay & people** | Pay runs, CSV export, contractor payments, documents, feedback notes, core reports, webhooks | First real pay period exported to a provider |
| **v0.4 Year-end & polish** | Year-end center, 1099-NEC data, PTO, availability, notifications, PWA | Year-end run completed for a test org |
| **v0.5 Photo studio pack** | `pack-photo-studio`, CRM webhook, post-production tracking | Studio runs a wedding season on it |
| **v1.0** | Hardening, security review, docs, hosted beta | External orgs running in production |

---

## 12. Success metrics

- A new org can go from install to first published schedule in **< 30 minutes**.
- Time from "shift dropped" to "shift covered" (median), shown in-product.
- Timesheets approved with **zero manual pay corrections** after export.
- At least 3 community packs or forks within 12 months of v1.
- Share of actions performed via API/MCP (shows the extensibility is used).

---

## 13. Risks and mitigations

| Risk | Mitigation |
|---|---|
| Users treat it as a tax-filing system | Clear UI language and docs; integrate providers rather than compute taxes |
| Overtime or pay calculation errors | Rules engine with exhaustive tests; show calculation breakdown on every pay line |
| Contractor misclassification encouraged by the tool | Separate contractor flows; classification checklist; warnings when contractors are scheduled like employees |
| PII breach | Encryption, least-privilege permissions, audit log, security review before v1 |
| AI agent takes unwanted actions | Agent inherits user permissions; money-moving actions need human confirmation; full audit |
| Scope creep toward a full ERP | This PRD's non-goals; new features go into packs first |

---

## 14. Open questions

1. **Team size and mix today:** how many W-2 employees vs 1099 contractors, and in
   which states? (Determines the first overtime and break rules to build.)
2. **Payroll provider:** which one do you use now (Gusto, QuickBooks, ADP, an
   accountant)? That becomes the first export format.
3. **Flat fee vs hourly:** are contractors paid per wedding, per hour, or both? Are any
   employees paid a flat amount per event? (Flat pay for non-exempt employees has
   overtime implications.)
4. **Claiming shifts:** first-come-first-served, or should a manager choose between
   people who asked?
5. **Post-production:** should editing work be scheduled as shifts with deadlines, or
   tracked as tasks with hours logged against them?
6. **Hosting:** self-host only at first, or a hosted version for your studio from day
   one?
7. **Tech stack:** any preference, or go with the TypeScript recommendation?
8. **Which tools should connect first** via webhooks/MCP (e.g. Dubsado, Google
   Calendar, Slack, Asana)?

---

## Appendix A. HR basics this system has to respect (US)

Plain-language notes for non-HR readers. Not legal advice.

- **W-2 employee vs 1099 contractor.** Employers withhold taxes for employees and owe
  overtime and minimum wage. Contractors run their own business. Classification
  depends on control and independence, not on the label. Several states (e.g.
  California's ABC test) are stricter than the IRS.
- **Exempt vs non-exempt.** Non-exempt employees must be paid overtime. Most hourly
  staff are non-exempt.
- **Overtime.** Federal: 1.5× for hours over 40 in a workweek. Some states add daily
  overtime. With several pay rates in one week, overtime is based on the weighted
  average of the rates.
- **Records.** Keep payroll records at least 3 years and time cards at least 2 years
  (federal); some states require longer.
- **Required forms.** Employees: W-4 (federal withholding), I-9 (work eligibility),
  often a state withholding form. Contractors: W-9.
- **Year-end.** Employers give employees a W-2 by January 31. Payers give contractors
  a 1099-NEC (above the threshold) by January 31.
- **Breaks.** No federal meal-break requirement, but many states have one.
