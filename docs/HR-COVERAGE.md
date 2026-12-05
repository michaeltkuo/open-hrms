# HR Coverage Review

**Purpose:** check the PRD against what an HR professional would expect from an HR
system, so nothing basic is missing. Companion to [PRD.md](PRD.md).

**Status:** Draft, written without an HR professional's review. Before anyone relies on
this in production, have it reviewed by an HR practitioner (SHRM-CP/SCP or PHR/SPHR)
and an employment attorney. This is not legal advice.

---

## 1. How to read this

The review walks the **employee lifecycle** (the way HR professionals usually think
about HR systems) and then the **compliance obligations** that sit across it. Each
item has a decision:

| Decision | Meaning |
|---|---|
| ✅ **In PRD** | Already covered; section given |
| ➕ **Added** | Missing from v0.2, added in v0.3 |
| 🔜 **Later** | Real need, deliberately after the proof of concept; data model leaves room |
| 🏦 **Provider** | Belongs to the payroll/benefits provider; we only store results |
| ➖ **Out** | Not planned |

"Size trigger" notes when a rule starts to apply, because many US employment laws
only apply above a headcount. The small reference org (2 W-2 employees) is below
almost all of them; the large one (30,000) is above all of them.

---

## 2. Employee lifecycle

### 2.1 Hire

| Item | What it is | Decision |
|---|---|---|
| Job requisitions, postings, candidate pipeline | Applicant tracking (ATS) | ➖ Out (integrate an ATS) |
| Offer letters / contractor agreements | Templates, terms, sending | ✅ PRD §6.4 |
| E-signature with audit trail | Name, timestamp, IP, device, document hash, consent to sign electronically | ✅ PRD §6.4 (OFR-5, strengthened) |
| **Contingent offers** | Offer depends on background check, drug test, references | ➕ Added (OFR-11) |
| **Background check consent** | FCRA requires a standalone disclosure and written consent; adverse action needs a pre-notice and a final notice | ➕ Added as an onboarding step type; actual checks via a provider 🔜 |
| Rehire | Returning worker keeps history; check rehire eligibility | ➕ Added (PPL-9) |

### 2.2 Onboard

| Item | Decision |
|---|---|
| W-4 (federal withholding), W-9 (contractors) | ✅ PRD §6.5 |
| State withholding form (Georgia: G-4; Florida has no state income tax) | ✅ PRD §6.5, rules table |
| **I-9**: Section 1 by day 1, Section 2 within 3 business days; stored separately from the personnel file; reverify expiring work authorization | ✅ PRD §6.5; ➕ added reverification reminders and separate storage (DOC-8, ONB-8) |
| **E-Verify** | ➕ Added as a tracked step (ONB-9); size triggers: Florida 25+ employees, Georgia over 10 (verify current law) |
| **State new-hire reporting** | Employers must report new employees to the state (Florida: within 20 days; Georgia: within 10 days, verify). ➕ Added (ONB-10): due date + export file |
| Direct deposit, emergency contact | ✅ PRD §6.5 |
| Policy / handbook acknowledgements | ✅ PRD §6.5; ➕ expanded into its own module (§6.14 Policies) |
| Equipment, accounts, first-day tasks | ✅ PRD §6.5 (ONB-5) |
| Contractor certificate of insurance, business license | ➕ Added (CON doc types, expiry tracking) |
| Voluntary self-identification (race/ethnicity, sex, veteran, disability) | ➕ Added (PPL-10): optional, kept separate from managers, used only for reporting 🔜 |

### 2.3 Manage the employment record

| Item | Decision |
|---|---|
| Worker profile, status, type, manager | ✅ PRD §6.2 |
| **Personnel actions**: dated changes for hire, pay change, promotion, transfer, manager change, leave, return, termination, rehire, each with reason, effective date, approver | ➕ Added (§6.13). This is the backbone of most HR systems and of audits |
| Compensation history | ✅ via agreement versions; ➕ surfaced in personnel actions |
| Employee self-service updates (address, name, bank, W-4 change) with approval where needed | ➕ Added (PPL-11) |
| Org chart / directory | 🔜 Later |
| Positions (seat exists even when empty) and headcount planning | 🔜 Later (large orgs) |
| Employment verification letters | 🔜 Later |

### 2.4 Time, scheduling, attendance

| Item | Decision |
|---|---|
| Clock in/out, timesheets, approvals | ✅ PRD §6.6 |
| Overtime (federal; Florida and Georgia follow federal, no daily overtime) | ✅ PRD §6.6 |
| Shift scheduling, swaps, open shifts | ✅ PRD §6.7 |
| **Minors**: hour and time-of-day limits for workers under 18 (federal and state; Florida has its own limits) | ➕ Added scheduling check (SCH-15) using date of birth |
| **Predictive scheduling** laws (advance notice, change premiums: e.g. NYC, San Francisco, Seattle, Chicago, Oregon) | 🔜 Later; rules table designed for it. Not applicable in Florida or Georgia |
| Attendance points / tardiness policies | 🔜 Later |

### 2.5 Pay

| Item | Decision |
|---|---|
| Gross pay calculation, pay runs, export | ✅ PRD §6.8 |
| Minimum wage check (federal $7.25; Florida $15.00 from Sept 30, 2026; Georgia follows federal for most employers) | ✅ PRD OFR-9, PRL; rates in rules table |
| Expense reimbursement | ✅ PRD PRL-2 (as earning type); full expense module 🔜 |
| Retro pay (late raise applied to past periods) | ➕ Added (PRL-8) |
| Final paycheck timing on termination (no special Florida/Georgia rule; other states are strict) | ➕ Added to offboarding (OFF-3) with rules-table due date |
| Tax withholding, net pay, deposits, tax filings | 🏦 Provider |
| Garnishments, child support orders | 🏦 Provider; we store the notice as a document |
| Pay equity analysis | 🔜 Later |

### 2.6 Time off and leave

v0.2 left time off out of v1. An HR professional would treat basic leave tracking as
core, so it moves into v1.

| Item | Decision |
|---|---|
| PTO / vacation / sick policies with accrual rules, balances, requests, approvals | ➕ Added (§6.15), P1 in v1 |
| Holiday calendar | ➕ Added |
| State and local paid sick leave mandates (none in Florida or Georgia; Georgia's "kin care" rule lets employees use sick leave for family care at 25+ employees) | ➕ Rules table |
| **FMLA** (12 weeks job-protected leave; 50+ employees within 75 miles) | 🔜 Later; leave cases with dates and document requests designed into §6.15 |
| Military leave (USERRA), jury duty, voting leave (Georgia: up to 2 hours) | ➕ Leave types available; eligibility logic 🔜 |
| Leaves of absence with return-to-work | ➕ Added (leave case) |
| Disability / accommodation requests (ADA, Pregnant Workers Fairness Act) | ➕ Added as a confidential HR case type (§6.16); medical documents stored separately |

### 2.7 Performance and development

| Item | Decision |
|---|---|
| Feedback notes, 1:1s, goals | ✅ PRD §6.9 |
| Corrective action / performance improvement plans | ✅ PRD FBK-6; ➕ PIP with dates and outcome |
| Training and certifications with expiry | ➕ Added (§6.17), P1 |
| Review cycles | 🔜 Later |
| Compensation planning (merit cycles) | 🔜 Later |

### 2.8 Employee relations

| Item | Decision |
|---|---|
| **HR cases**: complaints, harassment or discrimination reports, investigations, with restricted access, intake, notes, evidence, outcome, and anti-retaliation tracking | ➕ Added (§6.16). Kept separate from feedback: different access rules and retention |
| Anonymous reporting channel | 🔜 Later |
| Workplace injury reports and OSHA 300/300A/301 logs (most employers with 11+ employees in non-exempt industries) | ➕ Incident case type; OSHA log export 🔜 |

### 2.9 Offboard

v0.2 had a single termination field. Offboarding is its own process.

| Item | Decision |
|---|---|
| Termination personnel action: voluntary/involuntary, reason, last day, rehire eligibility | ➕ Added (§6.18) |
| Offboarding checklist: final pay, equipment return, access removal, exit interview | ➕ Added |
| Required notices: COBRA (20+ employees; provider usually sends), state separation notices (Georgia requires form DOL-800 at separation, verify) | ➕ Notice tasks in rules table |
| Contractor engagement end | ➕ Added (agreement end, final payment) |
| WARN Act (mass layoffs, 100+ employees) | 🔜 Later |

---

## 3. Compliance and reporting across the lifecycle

| Obligation | Size trigger | Decision |
|---|---|---|
| Record retention (payroll 3 yrs, time cards 2 yrs, I-9 3 yrs after hire / 1 yr after end, whichever later; personnel files per state) | All | ✅ PRD DOC-7, ➕ retention rules table |
| Separate confidential files (medical, I-9, self-ID kept apart from the general personnel file) | All | ➕ Added (DOC-8) |
| Labor law posters / required notices (electronic for remote workers) | All | ➕ Added to Policies (POL-4) |
| W-2 and 1099-NEC year-end | All | ✅ PRD §6.10 (provider files W-2) |
| **ACA**: track hours to determine full-time status (30+ hrs/week); 1095-C forms | 50+ full-time equivalents | 🔜 Later; time data already supports it. Provider usually files |
| **EEO-1** report (workforce by job category, race/ethnicity, sex) | 100+ employees (or 50+ federal contractors) | 🔜 Later; needs PPL-10 self-ID and job categories on roles (➕ field added) |
| VETS-4212, affirmative action plans | Federal contractors | ➖ Out for now |
| Workers' compensation class codes per role | All with employees | ➕ Field on roles (ROL-6) |
| Unemployment / reemployment tax | All with employees | 🏦 Provider |
| Contractor classification (IRS common-law test; stricter state tests) | All using contractors | ✅ PRD CON-5, OFR-9 |
| 1099 TIN matching | Payers filing 1099s | 🔜 Later (filing service) |
| Data privacy: SSN protection, access logging, breach response | All | ✅ PRD PPL-6, PLT-3 |
| Audit export (e.g. Department of Labor wage-hour audit: time + pay for a person and period) | All | ➕ Added (RPT-8) |

---

## 4. Florida and Georgia rule summary (v1 scope)

Starting values for the v1 rules tables. Every entry must carry a source and effective
date, and should be verified against the state agency before release.

| Rule | Federal | Florida | Georgia |
|---|---|---|---|
| Minimum wage | $7.25 | $15.00 (from Sept 30, 2026; CPI-indexed each Sept 30 from 2027); tipped $11.98 | $5.15 state, but federal $7.25 applies to nearly all employers |
| Overtime | Over 40 hrs/week | Federal only | Federal only |
| Meal/rest breaks (adults) | None required | None required (minors: yes) | None required |
| State income tax withholding form | W-4 | None (no state income tax) | G-4 |
| New-hire reporting | Required (state directory) | Within 20 days | Within 10 days (verify) |
| E-Verify mandate | Federal contractors | Private employers 25+ (a 2026 bill would extend to all; verify) | Private employers over 10 (verify) |
| Paid sick leave mandate | None | None | None (kin care rule at 25+ if sick leave offered) |
| Final paycheck | Next regular payday | No state rule | No state rule |
| Separation notice | — | — | DOL-800 (verify) |
| Voting leave | — | — | Up to 2 hours |

---

## 5. What changed in the PRD as a result

New PRD sections in v0.3: §6.13 Personnel actions, §6.14 Policies and
acknowledgements, §6.15 Time off and leave, §6.16 HR cases, §6.17 Training and
certifications, §6.18 Offboarding. New requirement IDs are listed in the PRD change
log.

## 6. Questions for an HR reviewer

1. Is anything in §2 marked 🔜 Later that a 10–50 person employer would consider
   essential on day one?
2. Is the separation of feedback notes, corrective actions and HR cases the right
   split for access control?
3. Which state rules should come after Florida and Georgia for the corporate demo
   (California and New York are the usual hardest cases)?
4. Are the retention periods complete for Florida and Georgia personnel files?
