# Open HRMS: Product Requirements Document

**Status:** Draft v0.4 · **Last updated:** 2026-12-06 · **License:** MIT

Companion: [HR Coverage Review](HR-COVERAGE.md), a check of this PRD against the
full employee lifecycle and US compliance obligations.

### Changes from v0.3

From the v0.1 trial (`docs/engineering/findings/2026-12-v0.1-trial.md`) and the roadmap review:
- **Pay bases** gain `per_unit` (with a unit label, e.g. "$0.50 per image") and `commission`
  (percentage of booked or collected revenue, optional base and draw) (OFR-3, PRL-2).
- **Contracting entity**: for contractors, the legal employer field is called the
  contracting entity in wording and UI (PPL-3, OFR-2).
- **Bulk import** (PPL-7) is scheduled for v0.2 with a Patriot employee-export column profile.
- **Accounts and notifications** move into v0.2: invites that link a login to a worker,
  password reset, session expiry, login rate limiting (PLT-7), in-app and email notifications (PLT-4).
- **Agent actions need a human** (PLT-8): agent tokens can propose but not complete selected
  operations; a person approves them. Agent tokens never read sensitive data.
- **Rules tables** for federal, Florida and Georgia ship in v0.2 as versioned data (ONB-6).
- **Webhooks** and **pay schedules** move to v0.3; **time off** moves to v0.4 so it feeds pay runs;
  **self-service pay and tax documents** in v0.4; every milestone ships its own MCP tools.
- **Corporate demo items** in v0.5: terminology, starter templates, scoped permissions (PLT-2).
- Employees can read their own personnel action history (PA, PPL-11).
- New milestone **v0.1.1 Hardening** before v0.2.

### Changes from v0.2

- **HR coverage review** added ([HR-COVERAGE.md](HR-COVERAGE.md)). Resulting new
  modules: personnel actions (§6.13), policies and acknowledgements (§6.14), time off
  and leave moved into v1 (§6.15), HR cases (§6.16), training and certifications
  (§6.17), offboarding (§6.18). Also: contingent offers, rehire, self-ID,
  I-9 reverification, E-Verify and new-hire reporting steps, minor scheduling limits,
  retro pay, confidential file separation, audit export.
- **v1 jurisdictions are federal, Florida and Georgia.** Other states come later
  through the same rules tables.
- **No payroll provider connection in v1.** Payroll export is a configurable column
  layout (export profiles). Research on Patriot is in §6.8.
- **E-signature** spelled out: typed name, consent, timestamp, IP, device, document
  hash.
- **Offer templates are the entry point.** Importing existing signed agreements moves
  to later.
- **Sector modules** (§7.3) describe how the generic core extends into industries,
  for demos and future work.

### Changes from v0.1

- **Removed vertical packs.** The product stays generic. Industry fit comes from
  configuration (role catalog, terminology, custom fields, templates), not from
  add-on code. Photography is now only a worked example.
- **Pay is attached to an agreement, not to a role.** Each worker has a
  *compensation agreement* (hourly, per event, per shift, salary, project fee) that
  comes from their offer.
- **Added hiring offers and onboarding as core (P0).** Draft an offer letter or
  contractor agreement, send it, and on acceptance it creates the worker, their pay
  terms, their roles and their onboarding checklist.
- **Designed for 2 to 30,000 workers in all 50 states.** Added legal employers
  (several EINs), work jurisdictions, and a rules layer driven by where people work.
- **Shift filling:** both self-service claiming and manager assignment, per shift.
- **Payroll:** manual export first (Patriot Software for the first user). Provider
  APIs (Gusto, ADP) come later.
- **Delivery:** v1 is a local, offline-capable desktop app as a proof of concept;
  hosted multi-user cloud is v2. Rust is evaluated in §10.

---

## 1. Summary

Open HRMS is an open-source HR system for organizations that mix W-2 employees and
1099 contractors, pay people in different ways (hourly, per event, flat fee,
salary), and staff work through shifts or events.

It covers the core HR loop: **offer → onboard → schedule → work → approve time →
export pay → year-end documents**, plus feedback and development. It is generic: the
same product should fit a 9-person studio and a 30,000-person multi-state employer,
with the difference handled by configuration and scale features rather than separate
products.

Every capability is exposed through a typed API and an **MCP server**, so AI agents
and other tools can work with HR data under the same permissions as a human user.

### 1.1 Goals

1. Run the full weekly loop for a small team with no outside tools other than a
   payroll provider.
2. Turn an accepted offer directly into a correctly configured worker (pay terms,
   roles, documents, onboarding) without re-typing.
3. Support any pay arrangement: hourly, per event, per shift, salary, project fee,
   and combinations.
4. Let shifts be filled by self-service claiming, manager assignment, or both.
5. Keep a data model and rules layer that can grow to many legal entities, every US
   state and tens of thousands of workers without a rewrite.
6. Be agent-ready: MCP server, webhooks and public API from the start.

### 1.2 Non-goals for v1

- **Calculating payroll taxes, net pay or filing with the IRS or states.** v1
  produces approved gross pay and exports it to the payroll provider. Tax
  calculation and filing stay with licensed providers.
- Benefits administration, retirement plans, health insurance.
- Applicant tracking (job postings, candidate pipelines). v1 starts at the offer.
- Full review cycles with calibration.
- Countries other than the US (the data model must not block them).
- Hosted multi-tenant cloud (v2).
- Connecting to payroll providers (v1 exports files only).
- State rules beyond Florida and Georgia in v1.

---

## 2. Market

Existing open-source HR systems are broad but heavy, and none combines flexible pay
agreements, a shift marketplace, and offer-to-onboarding in a small core:

| Project | Strengths | Gaps for this product |
|---|---|---|
| **OrangeHRM** (PHP) | Mature, large install base | Weak time and scheduling; no flexible pay agreements |
| **Frappe HR / ERPNext** (Python) | Full HR and payroll, very configurable | ERP-sized; steep to customize |
| **Odoo HR** (Python) | Polished, has planning | Open-core; best parts paid |
| **Horilla** (Django) | Modern, recruiting to payroll | Payroll is India-centric; no shift marketplace |
| **UKG / Deputy / When I Work / Homebase** | Excellent scheduling and time | Closed, per-seat pricing, limited extensibility |

**Positioning:** an open-source, agent-native alternative to the core of UKG: people,
time, scheduling, pay preparation and onboarding, without the enterprise suite around
it.

*(Competitor details come from general knowledge; verify before public use.)*

---

## 3. Users and personas

| Persona | Needs |
|---|---|
| **Owner / HR admin** | Configure the company, send offers, approve pay, run year-end |
| **Manager** | Build schedules, fill gaps, approve time, give feedback |
| **Employee (W-2)** | See and pick up shifts, clock in and out, see pay statements and W-2 |
| **Contractor (1099)** | Accept gigs, log hours or confirm completed work, see payments and 1099 |
| **Candidate** | Review and accept an offer, complete onboarding |
| **Accountant / payroll provider** | Clean pay-period export, year-end totals |
| **AI agent (MCP)** | Acts for one of the above with that person's permissions, fully audited |

### 3.1 Two reference organizations

The product is validated against both. Neither drives special-case code.

| | Small: event studio | Large: multi-state employer |
|---|---|---|
| Size | 2 W-2 employees, 6–7 1099 contractors | ~30,000 workers |
| Legal entities | 1 EIN | Several EINs |
| States | 1 | All 50 + DC |
| Pay | Per event (contractors), hourly (employees) | Hourly, salary, differentials, union scales |
| Scheduling | Events with crews; claim or assign | Thousands of shifts per week across locations |
| Payroll | Patriot Software, manual export | Provider integration, automated |
| Admins | Owner does everything | HR, payroll and managers with scoped access |

**Example (small):** a wedding is an *event* needing a lead, a second shooter and an
assistant. A contractor's agreement pays $600 per event as second shooter; an
employee's agreement pays $25/hr for editing and $30/hr as assistant. The second-shooter
shift is posted as claimable; the lead is assigned by the owner.

---

## 4. Product principles

1. **Generic core, configured fit.** Industry differences are handled by configuration
   (roles, terminology, fields, templates, rules), never by forked code paths.
2. **The agreement is the source of truth for pay.** What someone is paid comes from
   their signed offer or contract, stored as structured terms.
3. **Jurisdiction-aware.** Rules (overtime, breaks, required forms, retention) depend
   on the legal employer and the work location, not on hard-coded assumptions.
4. **Compliance-aware, not compliance-claiming.** Flag risk; leave filing to providers.
5. **Everything is an event.** Every change is audited and can trigger a webhook.
6. **Same core, local or cloud.** The offline proof of concept and the hosted version
   share one codebase.

---

## 5. Scope at a glance

| Module | v1 (local proof of concept) | v2+ |
|---|---|---|
| Organization & configuration | ✅ | Multi-tenant hosting |
| People | ✅ | Org chart, SCIM provisioning |
| Roles | ✅ | Job architecture, pay bands at scale |
| Offers & agreements | ✅ | e-signature integrations |
| Onboarding | ✅ | Integrations for I-9/E-Verify |
| Time & attendance | ✅ | Kiosk, geofence |
| Scheduling & shift board | ✅ | Auto-scheduling suggestions |
| Pay preparation & export | ✅ (configurable CSV/XLSX export) | Provider APIs (Gusto, ADP, Check) |
| Feedback & development | ✅ | Review cycles |
| Documents & year-end | ✅ | e-delivery of tax forms |
| Time off & leave | ✅ (PTO, holidays, leave cases) | FMLA eligibility, accrual edge cases |
| Personnel actions | ✅ | Approval chains |
| Policies & acknowledgements | ✅ | — |
| HR cases (complaints, investigations) | ✅ | Anonymous reporting |
| Training & certifications | P1 | LMS integration |
| Offboarding | ✅ | WARN Act |
| Jurisdictions | Federal, Florida, Georgia | All states |
| API, MCP, webhooks | ✅ (local) | Hosted, OAuth |

---

## 6. Functional requirements

Priority: **P0** = v1 blocker, **P1** = v1 if possible, **P2** = later.

### 6.1 Organization and configuration

| ID | Requirement | Pri |
|---|---|---|
| ORG-1 | **Legal employers**: one or more entities, each with name, EIN, address, pay schedules | P0 (one entity), P1 (several) |
| ORG-2 | **Work locations** with address and state; the state determines which rules apply | P0 |
| ORG-3 | Departments / teams (hierarchical) | P1 |
| ORG-4 | **Terminology**: rename core concepts in the UI (e.g. Event → "Wedding", "Job", "Project"; Shift → "Coverage") | P1 |
| ORG-5 | **Custom fields** on workers, events, shifts, agreements (text, number, date, select, link) | P0 |
| ORG-6 | **Starter templates**: an import file of roles, shift templates, offer templates and custom fields to get a new org going (e.g. "event services", "retail", "clinic"); plain data, not code | P1 |
| ORG-7 | Configuration export/import so one org's setup can be copied | P1 |

### 6.2 People

| ID | Requirement | Pri |
|---|---|---|
| PPL-1 | Worker record: legal and preferred name, contact, address, start/end date, status (candidate, onboarding, active, inactive, terminated) | P0 |
| PPL-2 | **Worker type**: `employee` (W-2) or `contractor` (1099); a person can change type over time with history kept | P0 |
| PPL-3 | Employees: FLSA status (`non_exempt` / `exempt`), legal employer, home work location | P0 |
| PPL-4 | Contractors: individual or business, business name, TIN type (SSN/EIN) | P0 |
| PPL-5 | Manager / approver assignment | P0 |
| PPL-6 | Sensitive data (SSN/TIN, bank, DOB) encrypted, permission-gated, access logged | P0 |
| PPL-7 | Bulk import from CSV with dry run and a saved column profile (first profile: Patriot employee export) | P0 (v0.2) |
| PPL-8 | Termination / offboarding (see §6.18) | P0 |
| PPL-9 | Rehire: returning worker keeps history; rehire-eligibility flag checked | P1 |
| PPL-10 | Voluntary self-identification (race/ethnicity, sex, veteran, disability), optional, hidden from managers, reporting only | P1 |
| PPL-11 | Self-service changes (address, legal name, bank, W-4/G-4) with approval where required; each creates a personnel action | P0 |
| PPL-12 | Date of birth stored (encrypted) to enforce minor-worker rules | P0 |

### 6.3 Roles

Roles describe kinds of work. They are configured per organization and used by
agreements, shifts and time entries.

| ID | Requirement | Pri |
|---|---|---|
| ROL-1 | Role catalog: name, description, default pay basis and rate (used as a suggestion in new offers) | P0 |
| ROL-2 | A role can be marked as allowed for employees, contractors, or both | P0 |
| ROL-3 | Creating an offer can create a new role inline if it doesn't exist | P0 |
| ROL-4 | Optional pay bands (min–max) per role with warnings when an agreement falls outside | P1 |
| ROL-5 | Required certifications per role (see §6.17); worker can't be scheduled without them | P1 |
| ROL-6 | Compliance fields on roles: workers' comp class code, EEO-1 job category, FLSA exempt eligibility | P1 |

### 6.4 Offers and compensation agreements

The offer is where pay terms are defined once. On acceptance it becomes the worker's
**compensation agreement**, which drives scheduling eligibility, pay calculation and
onboarding.

```
Offer template ─▶ Draft offer ─▶ Sent ─▶ Accepted ─┬─▶ Worker (created or updated)
                                  │                 ├─▶ Compensation agreement
                                  └─▶ Declined/Expired ├─▶ Role qualifications
                                                    └─▶ Onboarding checklist
```

| ID | Requirement | Pri |
|---|---|---|
| OFR-1 | **Offer templates** with merge fields, separate defaults for W-2 offer letters and 1099 contractor agreements / work-for-hire | P0 |
| OFR-2 | Draft an offer: worker type, legal employer, roles, pay terms (below), start date, location, schedule expectations, custom clauses | P0 |
| OFR-3 | **Structured pay terms**, one or more lines: basis (`hourly`, `per_event`, `per_shift`, `daily`, `salary`, `project_fee`, `per_unit` with a unit label, `commission` as a percentage of booked or collected revenue with optional draw), amount, role it applies to (or all), extras (travel, mileage, per diem, overtime eligibility) | P0 |
| OFR-4 | Generate the letter as PDF from the template and terms; send by email with a link to review | P0 |
| OFR-5 | Candidate accepts or declines in the app with an **e-signature record**: consent to sign electronically, typed full name, timestamp, IP address, device/browser, and a hash of the exact document signed. The signed PDF gets a signature certificate page | P0 |
| OFR-6 | On acceptance: create/update worker, create the agreement, add role qualifications, generate onboarding checklist | P0 |
| OFR-7 | **Amendments**: a raise or new role creates a new effective-dated agreement version; history kept | P0 |
| OFR-8 | **Import an existing agreement**: upload a signed PDF; AI proposes the structured terms; a person confirms before saving | P2 |
| OFR-9 | Warnings: employee on per-event pay without overtime handling; contractor agreement with employee-like control terms; pay below minimum wage for the work location | P1 |
| OFR-10 | e-signature provider integration (DocuSign, Dropbox Sign, etc.) | P2 |
| OFR-11 | **Contingent offers**: conditions (background check, drug test, references, license) that must be cleared before the start date; FCRA disclosure and consent as an onboarding step | P1 |
| OFR-12 | Offer approval before sending (e.g. HR approves pay outside the band) | P1 |

**Pay resolution** for any piece of work: shift pay override → agreement line for that
role → agreement default line → role default.

### 6.5 Onboarding

| ID | Requirement | Pri |
|---|---|---|
| ONB-1 | Checklist generated from worker type + legal employer + work state + roles | P0 |
| ONB-2 | Built-in steps: personal info, tax form (W-4 or W-9), state withholding form where required, I-9 (employees), direct deposit, emergency contact, policy acknowledgements, custom tasks | P0 |
| ONB-3 | Worker completes steps through a self-service portal; uploads or fills forms | P0 |
| ONB-4 | Admin sees progress across all onboarding workers; reminders for overdue steps | P0 |
| ONB-5 | Tasks assigned to others (e.g. IT: create account; manager: first-day walkthrough) | P1 |
| ONB-6 | **State rules table**: which forms and notices are required per state (e.g. state W-4 equivalents, wage notices); maintained as data and versioned | P1 |
| ONB-7 | Worker is not schedulable until required steps are done (configurable) | P1 |
| ONB-8 | **I-9**: Section 1 by first day, Section 2 within 3 business days (deadline tracked); reverification reminders before work authorization expires | P0 |
| ONB-9 | **E-Verify** step tracked (case number, result) where required by state and size | P1 |
| ONB-10 | **State new-hire report**: due date per state (Florida 20 days, Georgia 10 days) and an export file for submission | P0 |

> I-9 requires the employer to physically or remotely examine documents within
> 3 business days of hire. v1 records completion and stores copies; E-Verify
> integration is later.

### 6.6 Time and attendance

| ID | Requirement | Pri |
|---|---|---|
| TIME-1 | Clock in/out tied to a role and optionally a shift/event | P0 |
| TIME-2 | Breaks (paid/unpaid) | P0 |
| TIME-3 | Manual entries and edits with reason; original kept | P0 |
| TIME-4 | Timesheets per pay period: draft → submitted → approved → locked | P0 |
| TIME-5 | Manager approval, comments, bulk approve | P0 |
| TIME-6 | Exceptions: missed punch, overlap, far from scheduled time, unscheduled work | P0 |
| TIME-7 | **Overtime rules per jurisdiction** as versioned data: federal weekly >40h for v1 (Florida and Georgia follow federal); the same tables later hold state daily/7th-day rules (California, Alaska, Nevada, Colorado) | P0 |
| TIME-8 | Overtime with several rates or non-hourly pay uses the **regular rate** (weighted average including per-event pay and non-discretionary bonuses) | P0 |
| TIME-9 | Rounding rules | P1 |
| TIME-10 | Meal/rest break rules per state with warnings | P1 |
| TIME-11 | **Contractor work logs**: completed-gig confirmation or optional hours, separate from employee timesheets | P0 |

### 6.7 Scheduling and shift board

| ID | Requirement | Pri |
|---|---|---|
| SCH-1 | **Events**: optional container with name, date(s), location, notes, custom fields | P0 |
| SCH-2 | **Shifts**: start/end, role, location, event, headcount, notes, pay override | P0 |
| SCH-3 | **Fill method per shift**: `assign` (manager/admin picks), `claim` (first come, first served), `request` (workers request, manager chooses); org default configurable | P0 |
| SCH-4 | **Shift board** listing claimable shifts the worker is qualified for (by role in their agreement) | P0 |
| SCH-5 | **Drop**: worker offers their shift to the board; they stay responsible until it's taken | P0 |
| SCH-6 | **Swap**: two workers trade; optional approval | P0 |
| SCH-7 | Contractor gigs are **offered**, and the contractor accepts or declines | P0 |
| SCH-8 | Conflict checks: double booking, availability, rest time, projected overtime | P0 |
| SCH-9 | Views: week, month, by person, by event, by location | P0 |
| SCH-10 | Publish and notify; re-notify on change | P0 |
| SCH-11 | Availability and time-off blocks | P1 |
| SCH-12 | Shift templates (crew sets) | P1 |
| SCH-13 | Labor cost preview from agreements | P1 |
| SCH-14 | iCal feed per worker | P1 |
| SCH-15 | **Minor-worker limits**: block or warn when a worker under 18 is scheduled outside federal/state hour and time-of-day limits | P1 |

### 6.8 Pay preparation and export

| ID | Requirement | Pri |
|---|---|---|
| PRL-1 | Pay schedules per legal employer (weekly, biweekly, semi-monthly, monthly) | P0 |
| PRL-2 | **Pay run**: approved time + completed gigs + extras → gross pay lines by worker, role, earning type (regular, OT, double time, per-event, flat, bonus, reimbursement) | P0 |
| PRL-3 | Review with per-line calculation explanation; lock when final | P0 |
| PRL-4 | **Export profiles**: admin defines the columns, order, names, earning codes and file type (CSV/XLSX); ships with a generic profile and a printable pay-entry worksheet; provider-specific profiles can be added as data | P0 |
| PRL-5 | Contractor payments recorded (amount, date, method, linked events) | P0 |
| PRL-6 | Import net pay and tax totals back from the provider for records and year-end | P1 |
| PRL-7 | Provider API connectors (Gusto, ADP, Check) | P2 |
| PRL-8 | Retro pay: a back-dated rate change creates adjustment lines in the next pay run | P1 |

> **Patriot Software research (Dec 2026):** Patriot's help center documents spreadsheet
> imports for its *accounting* product (chart of accounts, vendors and contractors,
> bank transactions), but no CSV import of payroll hours or earnings was found, and one
> article says time-off balances must be entered by hand. Patriot sells its own Time &
> Attendance add-on that feeds payroll internally. For v1 this means the printable
> pay-entry worksheet (one block per worker, in pay-entry order) is the practical
> path; a vendor-import profile for contractors in Patriot Accounting may be useful.
> Confirm with Patriot support before building anything specific.

### 6.9 Feedback and development

| ID | Requirement | Pri |
|---|---|---|
| FBK-1 | Feedback notes on a person, optionally linked to an event/shift | P0 |
| FBK-2 | Visibility: private to author's chain, shared with worker, HR only | P0 |
| FBK-3 | 1:1 conversations with action items and follow-up dates | P0 |
| FBK-4 | Development goals with check-ins | P1 |
| FBK-5 | Self-reflection and feedback requests | P1 |
| FBK-6 | Documented incidents / corrective actions with acknowledgement | P1 |
| FBK-7 | Contractor performance notes (kept separate from employee performance management) | P1 |
| FBK-8 | Review cycles | P2 |

### 6.10 Documents and year-end

| ID | Requirement | Pri |
|---|---|---|
| DOC-1 | Document store per worker: type, file, dates, expiry, source (upload, generated offer, onboarding form) | P0 |
| DOC-2 | Required-document rules by worker type and state; missing items flagged | P0 |
| DOC-3 | **Year-end center**: per year and legal employer, each worker's W-2 or 1099-NEC with status (not started, data ready, filed, delivered, corrected) and the totals behind it | P0 |
| DOC-4 | 1099-NEC data export (payer, recipient, TIN, box 1) for filing services; threshold configurable by year | P0 |
| DOC-5 | Attach the filed W-2/1099 PDF (from the provider or filing service) and make it visible to the worker | P0 |
| DOC-6 | Worker self-service: pay statements, tax forms, signed agreements | P0 |
| DOC-7 | Retention rules per document type with purge reminders | P1 |
| DOC-8 | **Confidential file separation**: medical, I-9 and self-ID records stored apart from the general personnel file, with their own permissions | P0 |

### 6.11 Reports

| ID | Requirement | Pri |
|---|---|---|
| RPT-1 | Hours and pay by worker, role, event, location, period | P0 |
| RPT-2 | Labor cost per event: scheduled vs actual | P0 |
| RPT-3 | Overtime | P0 |
| RPT-4 | Year-to-date earnings, W-2 and 1099 separately | P0 |
| RPT-5 | Onboarding status; missing / expiring documents | P0 |
| RPT-6 | Headcount and turnover | P1 |
| RPT-7 | All reports exportable to CSV and available via API/MCP | P0 |
| RPT-8 | **Audit export**: for a worker and date range, all time entries, edits, approvals, pay lines and agreements in one package (e.g. for a wage-hour audit) | P1 |
| RPT-9 | Compliance dashboard: overdue I-9s, new-hire reports, expiring authorizations and certifications, unsigned policies | P1 |

### 6.12 Platform

| ID | Requirement | Pri |
|---|---|---|
| PLT-1 | RBAC: Owner, HR Admin, Payroll Admin, Manager, Employee, Contractor, Accountant (read-only), Investigator (HR cases only) | P0 |
| PLT-2 | Scoped permissions by legal employer, location, department | P1 (designed for in v1 schema) |
| PLT-3 | Audit log of every change with actor (user, agent, system), before/after | P0 |
| PLT-4 | Notifications: in-app and email | P0 |
| PLT-5 | SSO (SAML/OIDC) and SCIM provisioning | P2 |
| PLT-6 | 2FA for admin roles | P1 |
| PLT-7 | Accounts: invite links a login to a worker; password set/reset by emailed link; sessions expire (30 days); login rate limiting and temporary lockout; sign out revokes the token | P0 |
| PLT-8 | Human confirmation for agents: agent tokens never read or write sensitive data or manage users; configured operations (e.g. approving personnel actions, sending offers) by an agent become **pending actions** a person approves or rejects | P0 |

### 6.13 Personnel actions

Every change to someone's employment is a dated, approved **personnel action**. This
is the employment history HR and auditors rely on.

| ID | Requirement | Pri |
|---|---|---|
| PA-1 | Action types: hire, rehire, pay change, role added/removed, promotion, transfer (location/department/legal employer), manager change, type change (contractor ↔ employee), leave start/return, termination | P0 |
| PA-2 | Each action has effective date, reason code, notes, requested by, approved by | P0 |
| PA-3 | Future-dated actions take effect automatically on their date | P1 |
| PA-4 | Approval routing (e.g. manager → HR) configurable per action type | P1 |
| PA-5 | Employment history timeline on each worker | P0 |

### 6.14 Policies and acknowledgements

| ID | Requirement | Pri |
|---|---|---|
| POL-1 | Policy library (handbook, code of conduct, PTO policy, safety…) with versions | P0 |
| POL-2 | Assign policies by worker type, location, role; require acknowledgement (e-signature record as in OFR-5) | P0 |
| POL-3 | New version → re-acknowledgement requested; status report | P1 |
| POL-4 | Required labor-law notices published electronically to remote/mobile workers | P1 |

### 6.15 Time off and leave

| ID | Requirement | Pri |
|---|---|---|
| PTO-1 | Time-off types (vacation, sick, personal, unpaid, bereavement, jury duty, military, voting) configurable per org | P1 |
| PTO-2 | Policies: accrual (per hour worked, per pay period, annual grant), caps, carryover, waiting period, by worker type and location | P1 |
| PTO-3 | Requests, approval, balance view, calendar; approved time off blocks scheduling | P1 |
| PTO-4 | Holiday calendar per legal employer; holiday pay rules feed pay runs | P1 |
| PTO-5 | **Leave cases** for longer absences: dates, type, documents requested/received, intermittent days, return-to-work; medical documents in the confidential file | P1 |
| PTO-6 | FMLA eligibility and entitlement tracking | P2 |

### 6.16 HR cases

Separate from feedback because access, confidentiality and retention are stricter.

| ID | Requirement | Pri |
|---|---|---|
| CASE-1 | Case types: complaint, harassment/discrimination report, investigation, accommodation request, workplace injury, other | P1 |
| CASE-2 | Intake (by HR, manager, or the worker), parties involved, timeline, notes, evidence files, outcome | P1 |
| CASE-3 | Access limited to assigned investigators and HR; the subject of a complaint never sees it; every view is logged | P1 |
| CASE-4 | Retaliation watch: flags negative personnel actions against a reporting party within a set period | P2 |
| CASE-5 | Injury cases produce OSHA 300/301 data | P2 |

### 6.17 Training and certifications

| ID | Requirement | Pri |
|---|---|---|
| TRN-1 | Training items and certifications (e.g. CPR, drone license, food handler) with issue and expiry dates and uploaded proof | P1 |
| TRN-2 | Required per role (ROL-5); expiry reminders; scheduling blocks if missing | P1 |
| TRN-3 | Assign training with due dates; completion tracking | P1 |

### 6.18 Offboarding

| ID | Requirement | Pri |
|---|---|---|
| OFF-1 | Termination action: voluntary/involuntary, reason, notice date, last day worked, rehire eligibility | P0 |
| OFF-2 | Offboarding checklist from worker type and state: equipment return, access removal, final timesheet, exit interview, required notices (e.g. Georgia separation notice) | P0 |
| OFF-3 | Final pay flagged into the right pay run with the state due date from the rules table | P0 |
| OFF-4 | Future shifts released to the board; open requests cancelled | P0 |
| OFF-5 | Contractor engagement end: agreement end date, final payment, return of materials | P0 |
| OFF-6 | Former workers keep self-service access to pay statements and tax forms | P1 |

---

## 7. Extensibility: configuration, API, MCP

Customization happens in three layers, in this order of preference:

1. **Configuration** (no code): roles, terminology, custom fields, templates, rule
   tables, permissions.
2. **Integrations** (code outside the app): REST API, webhooks, MCP server.
3. **Fork** (code inside the app): for teams that want a different product.

### 7.1 MCP server

Built into the app. Authenticates as a user (local token in v1, OAuth in v2) and
inherits that user's permissions. Every call is audited as `actor_type = agent`.

| Tool | Example |
|---|---|
| `list_open_shifts`, `claim_shift`, `drop_shift`, `request_swap` | "Give away my Oct 12 shift." |
| `create_event`, `create_shifts`, `assign_shift` | "Set up a June 6 event with a lead, second and assistant." |
| `find_coverage` | "Who is qualified and free Saturday?" |
| `draft_offer` | "Draft a 1099 agreement for Sam at $600 per event as second shooter." |
| `extract_agreement_terms` | "Read this signed contract and fill in Sam's pay terms." |
| `onboarding_status` | "Who hasn't finished onboarding?" |
| `approve_timesheets` | "Approve every timesheet with no exceptions." |
| `labor_cost_report`, `year_end_status` | "Which contractors still need a 1099?" |
| `add_feedback_note` | "Note that Ana handled the formals really well." |

Actions that send offers, change pay terms or lock a pay run need **human
confirmation** by default: the tool creates a pending action that a person approves.

### 7.2 Webhooks

Signed events for every state change (`offer.accepted`, `shift.claimed`,
`timesheet.approved`, `payrun.locked`, …). In v1 local mode they post to URLs the
admin configures (useful for n8n, Zapier, Slack).

### 7.3 Sector modules (future)

The core stays generic. A **sector module** is a published bundle of configuration
(roles, terminology, custom fields, templates, rule tables) plus, only where needed,
extra screens that use the public API. Modules let one install be shown as "the HR
system for *your* industry" without changing the core.

| Sector | What the module adds |
|---|---|
| **Events & creative services** (weddings, catering, AV, production) | Event crews, per-event pay, travel and per diem, post-production work with due dates, client CRM triggers |
| **Hospitality & retail** | Tip handling and tip credits, predictive-scheduling rules, high-volume shift board, kiosk clock-in |
| **Healthcare** | License and credential tracking with primary-source verification, shift differentials, on-call pay |
| **Construction & field services** | Certified payroll and prevailing wage (Davis-Bacon), job-site time, union scales, safety training |
| **Professional services & corporate** | Salaried staff, review cycles, positions and org chart, multi-entity, SSO/SCIM, EEO-1 and ACA reporting |
| **Staffing & gig platforms** | Large contractor pools, client sites, bill rate vs pay rate, classification controls |

In v1 these are roadmap items for demos; the core requirements above are what get
built.

---

## 8. Data model (core entities)

```
LegalEmployer (name, ein, address)
  ├─ PaySchedule
  └─ WorkLocation (address, state, time_zone)

Organization config: Role, Department, CustomFieldDef, Terminology,
                     OfferTemplate, ShiftTemplate, RuleSet (jurisdiction, version, rules)

Worker (type: employee|contractor, status, legal_employer_id, home_location_id,
        flsa_status, manager_id, custom_fields)
  ├─ SensitiveData (encrypted)
  ├─ Offer (template_id, status, terms, sent_at, accepted_at, document_id)
  ├─ CompensationAgreement (version, effective_from, effective_to, offer_id?)
  │    └─ PayTerm (basis, amount, role_id?, overtime_eligible, extras)
  ├─ RoleQualification (role_id, from, to)
  ├─ OnboardingTask (type, status, due_at, assignee_id, document_id?)
  ├─ Document (type, file, expires_at, source)
  ├─ TaxForm (year, legal_employer_id, form, status, totals, document_id)
  ├─ Availability
  └─ FeedbackNote / Conversation / Goal / Incident

Event (name, starts_at, ends_at, location_id, custom_fields)
  └─ Shift (role_id, starts_at, ends_at, headcount, fill_method, status, pay_override)
       ├─ ShiftAssignment (worker_id, status)
       └─ SwapRequest / DropRequest / ShiftRequest

TimeEntry (worker_id, role_id, shift_id?, clock_in, clock_out, breaks, edits)
Timesheet (worker_id, period, status, approved_by)
WorkLog (contractor gig completion: worker_id, shift_id/event_id, amount, hours?)

PayRun (legal_employer_id, period, status)
  └─ PayLine (worker_id, role_id, earning_type, hours, rate, amount, explanation)
ContractorPayment (worker_id, amount, paid_at, method, links)

PersonnelAction (worker_id, type, effective_date, reason, requested_by, approved_by, payload)
Policy (version) ─ PolicyAcknowledgement (worker_id, signature_record)
TimeOffType, TimeOffPolicy, TimeOffBalance, TimeOffRequest, LeaveCase
HrCase (type, parties, access_list, notes, evidence, outcome)
Certification (worker_id, kind, issued_at, expires_at, document_id)
SignatureRecord (signer, typed_name, consent_at, signed_at, ip, user_agent, document_hash)
RuleSet (jurisdiction: federal|FL|GA|…, topic, effective_from, source_url, data)
ExportProfile (columns, mappings, format)

AuditLog, Notification, WebhookSubscription, ApiToken
```

- Money: integer cents + currency.
- Time: UTC plus the work location's time zone for pay-day and workweek boundaries.
- Every table has `organization_id` from day one so the local app can become
  multi-tenant in v2 without a migration of meaning.

---

## 9. Non-functional requirements

| Area | v1 (local) | v2 (cloud) |
|---|---|---|
| Scale | 1 org, up to ~500 workers | 30,000+ workers per tenant; many tenants |
| Performance | Schedule views < 1 s | Same at 30k: paginated, indexed, background pay runs |
| Security | Encrypted database file or field-level encryption; OS keychain for keys; login rate limiting (PLT-7) | Field-level encryption with KMS, ASVS L2, pen test |
| Backup | One-click backup / restore to a file | Managed backups, point-in-time recovery |
| Retention | Payroll records ≥ 3 years, time cards ≥ 2 years (federal); state overrides | Same |
| Accessibility | WCAG 2.2 AA | Same |
| Testing | Table-driven tests for every pay and overtime rule with worked examples | Same plus load tests |

---

## 10. Technical approach

### 10.1 The v1 delivery problem

An offline desktop app on one computer works well for the admin, but employees and
contractors also need to claim shifts and clock in from their phones. Two options for
the proof of concept:

- **Admin-only demo:** everything runs on one machine; worker actions are done by the
  admin or simulated. Fastest to build; proves the model and the pay engine.
- **Local server mode:** the desktop app also serves the worker web pages on the
  local network (or through a tunnel), so phones on the same Wi-Fi can use it. More
  realistic; slightly more work.

Recommendation: build admin-only first, with the API designed so local server mode
is a setting, not a rewrite.

### 10.2 Stack: Rust is a good fit

Rust works well here, and it fits the offline-first then cloud plan:

| Layer | Choice | Notes |
|---|---|---|
| Desktop shell | **Tauri 2** | Rust-based desktop app, small installers for Mac/Windows/Linux; same UI can be served on the web later |
| Core | **Rust** crates: domain model, pay and overtime engine, rules, scheduling | Strong types and no floating-point surprises for money; fast enough for 30k-worker pay runs |
| API | **Axum** HTTP server, OpenAPI via `utoipa` | Runs inside the desktop app locally; the same binary is the cloud server in v2 |
| Database | **SQLite** locally, **Postgres** in the cloud, via `sqlx` | Same queries for both, with care; migrations from day one |
| UI | **TypeScript + React** (Vite), Tailwind, shadcn/ui | Rendered in Tauri now, in the browser later |
| MCP | Official Rust MCP SDK (`rmcp`) | Exposed by the same server |
| PDF | Typst (Rust) for offer letters and reports | Templates as files |

**Trade-offs vs all-TypeScript:**
- Rust: safer money and rules logic, one fast binary for desktop and server, smaller
  apps. Slower to write, smaller pool of contributors, and Vercel isn't a natural host
  (AWS, Fly.io or a container platform are; the UI can still sit on Vercel).
- All-TypeScript (Electron or Tauri + Node, SQLite/Postgres): faster to build and easier
  for contributors; less performant and weaker type guarantees around money.

Recommendation: **Rust core + TypeScript UI.** The pay engine is the part that must be
correct, and that is where Rust pays off. Keep the UI in TypeScript where iteration is
fastest.

### 10.3 Repository layout

```
crates/
  core/        domain types, pay terms, rules engine (no I/O)
  store/       sqlx persistence (SQLite + Postgres)
  api/         Axum routes, auth, OpenAPI
  mcp/         MCP server
  pdf/         offer letters, reports
apps/
  desktop/     Tauri shell
  web/         React UI
rules/         jurisdiction rule tables (federal, FL, GA in v1), versioned data with sources
templates/     starter configuration files and offer templates
docs/
```

---

## 11. Roadmap

| Milestone | Scope | Exit criteria |
|---|---|---|
| **v0.1 Foundation** | Repo, Tauri + Axum + SQLite skeleton, legal employer, locations, roles, workers, personnel actions, audit log, RBAC, MCP skeleton | Admin sets up a company and workers; an agent lists workers over MCP |
| **v0.1.1 Hardening** | Trial findings F1–F16: write concurrency, agent-token guards, worker lifecycle rules, safe partial updates, validation and error shape, pagination, personnel actions and edit forms in the web UI | No 500s under parallel writes; findings retested |
| **v0.2 Offers & onboarding** | Rules tables (federal/FL/GA), notifications, accounts and invites, pending agent actions, bulk CSV import, offer templates, compensation agreements (incl. per-unit and commission), e-signature record, offers, onboarding checklists (W-4/G-4/W-9/I-9, new-hire report), policies & acknowledgements, document store with confidential files, worker portal, MCP tools | An offer sent to a contractor and an employee each turn into a fully configured, onboarded worker |
| **v0.3 Scheduling & time** | Pay schedules and periods, events, shifts, assign / claim / request, drop, swap, shift board, clock in/out, timesheets, contractor work logs, federal overtime, FL/GA minimum wage, minor limits, webhooks, MCP tools | A full week scheduled, worked and approved |
| **v0.4 Pay & year-end** | Time off & holidays, pay runs with explanations, export profiles + pay-entry worksheet, contractor payments, commission and per-unit pay, retro pay, year-end center, 1099-NEC export, worker pay and tax documents, MCP tools | A real pay period entered into the payroll provider from the export |
| **v0.5 People management** | Feedback, goals, corrective actions, HR cases, training & certifications, offboarding, core reports, compliance dashboard, terminology, starter templates, scoped permissions, MCP tools | Studio runs a month on it end to end |
| **v1.0 POC complete** | Local server mode for phones, backups, demo data set for a sector-module walkthrough, docs | Studio uses it locally; corporate demo given |
| **v2 Cloud** | Postgres, multi-tenant, OAuth, hosting on AWS (or similar), more states, several legal employers, scoped permissions, SSO/SCIM, provider APIs, first sector module | First organization over 1,000 workers |

---

## 12. Success metrics

- New org from install to first published schedule in under 30 minutes.
- Accepted offer to fully configured worker with zero re-typing.
- Pay-period export entered into the payroll provider with zero corrections.
- Median time to cover a dropped shift.
- Share of actions done through API/MCP.

---

## 13. Risks

| Risk | Mitigation |
|---|---|
| Users treat it as a tax-filing system | Clear wording; provider handles taxes and filing |
| Pay or overtime errors (especially per-event pay for employees) | Rules engine in Rust with exhaustive worked-example tests; explanation on every pay line |
| Contractor misclassification encouraged by the tool | Separate contractor flows (offers not assignments, work logs not timesheets); warnings |
| 50-state rules are large and change often | Rules as versioned data with sources and effective dates; ship federal + a few states first; community-maintained tables |
| PII on a local machine | Encrypted storage, OS keychain, backups encrypted, clear guidance |
| Rust slows early progress | Keep the UI in TypeScript; limit Rust to core, API and rules |
| Offline v1 can't serve workers' phones | Local server mode planned in v1.0 |

---

## 14. Open questions

1. **HR review:** can we get an HR professional to review [HR-COVERAGE.md](HR-COVERAGE.md)
   before v1.0? (Even one hour with a SHRM-certified practitioner would help.)
2. **Corporate demo:** what does the VP's organization care about most (scheduling at
   scale, compliance, contractors, AI agents)? That sets what the v1.0 demo data shows.
3. **Patriot:** confirm with Patriot support whether payroll hours can be imported;
   until then, the pay-entry worksheet is the target.

---

## Appendix A. US HR basics this system has to respect

Plain-language notes for non-HR readers. Not legal advice.

- **W-2 employee vs 1099 contractor.** Employees get tax withholding, minimum wage and
  overtime. Contractors run their own business. Classification depends on control and
  independence, not the label; some states (e.g. California's ABC test) are stricter
  than the IRS.
- **Exempt vs non-exempt.** Non-exempt employees must get overtime. Most hourly staff
  are non-exempt.
- **Overtime.** Federal: 1.5× the regular rate for hours over 40 in a workweek. Some
  states add daily overtime. If an employee is paid per event or at several rates, the
  regular rate is the weighted average of all straight-time pay over hours worked.
- **Records.** Payroll records at least 3 years, time cards at least 2 years
  (federal); some states require longer.
- **Forms.** Employees: W-4, I-9, often a state withholding form and wage notice.
  Contractors: W-9.
- **Year-end.** W-2 to employees and 1099-NEC to contractors over the threshold, both
  by January 31. The 1099 threshold was $600 through 2025 and, under 2025 legislation,
  $2,000 for payments from 2026 (verify with an accountant).
- **Breaks.** No federal meal-break requirement; many states have one.
