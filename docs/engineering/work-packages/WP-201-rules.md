# WP-201: Jurisdiction rules tables (federal, Florida, Georgia)

Read `../v0.2-design.md` first. PRD ONB-6, ONB-8, ONB-9, ONB-10, OFR-9; values in `docs/HR-COVERAGE.md` §4.
Pure data + pure functions. No database.

## Files you own
- `crates/core/src/rules.rs` (stub exists)
- `crates/core/rules/federal.json`, `crates/core/rules/fl.json`, `crates/core/rules/ga.json` (new)
- `crates/api/src/routes/rules.rs` (stub exists)

## Data
Each JSON file is embedded with `include_str!` and parsed once (`std::sync::LazyLock`). Every value carries
`source` (URL or statute) and `effective` (date). Shape (`federal.json`; states use the same keys, omit what
does not apply):
```json
{
  "code": "US",
  "minimum_wage": [{"effective": "2009-07-24", "cents": 725, "tipped_cents": 213, "source": "29 U.S.C. 206; DOL"}],
  "overtime": {"weekly_hours": 40, "daily_hours": null, "source": "29 U.S.C. 207"},
  "new_hire_report_days": null,
  "everify": null,
  "withholding_form": "W-4",
  "separation_notice": null,
  "retention_years": {"payroll": 3, "time_cards": 2, "i9_after_hire": 3, "i9_after_end": 1, "personnel_file": 3},
  "verify": []
}
```
Values (also in HR-COVERAGE §4):
- Federal: minimum wage $7.25 from 2009-07-24, tipped $2.13.
- Florida (`FL`): minimum wage history $13.00 / tipped $9.98 from 2024-09-30; $14.00 / $10.98 from 2025-09-30;
  $15.00 / $11.98 from 2026-09-30 (source: Fla. Const. art. X §24; floridajobs.org). `new_hire_report_days: 20`.
  `everify: {"min_employees": 25, "source": "Fla. Stat. 448.095"}`. `withholding_form: null`.
- Georgia (`GA`): state minimum wage $5.15 (O.C.G.A. 34-4-3); `new_hire_report_days: 10`;
  `everify: {"min_employees": 11, "source": "O.C.G.A. 13-10-91; 36-60-6"}`; `withholding_form: "G-4"`;
  `separation_notice: {"form": "DOL-800", "source": "Ga. Comp. R. & Regs. 300-2-4-.02"}`.
- Put every value marked "verify" in HR-COVERAGE into that file's `verify` list as a short string.

## Functions (`rules.rs`)
```rust
pub struct MinimumWage { pub cents: Cents, pub tipped_cents: Cents, pub source: String, pub effective: NaiveDate }
/// The higher of federal and the state rate in force on `on`. Unknown state → federal.
pub fn minimum_wage(state: &str, on: NaiveDate) -> MinimumWage
pub fn overtime_weekly_hours(state: &str) -> u32            // 40 for US/FL/GA
pub fn new_hire_report_due(state: &str, hire_date: NaiveDate) -> Option<NaiveDate>  // hire + days
pub fn everify_required(state: &str, employee_count: u32) -> bool
pub fn withholding_form(state: &str) -> Option<&'static str>   // "G-4" for GA
/// I-9 Section 2: the third business day (Mon–Fri) after the first day of work.
/// Monday start → Thursday; Thursday → Tuesday; Friday → Wednesday. Holidays are ignored in v0.2 (document it).
pub fn i9_section2_due(first_day: NaiveDate) -> NaiveDate
pub fn add_business_days(d: NaiveDate, n: u32) -> NaiveDate
pub struct Requirement { pub key: &'static str, pub title: &'static str, pub kind: RequirementKind,
    pub assignee: Assignee, pub form_key: Option<&'static str>, pub due: DueRule, pub required: bool, pub source: &'static str }
pub enum RequirementKind { Form, Upload, Employer }          // serde snake_case
pub enum Assignee { Worker, Employer }
pub enum DueRule { BeforeStart, OnStart, BusinessDaysAfterStart(u32), DaysAfterStart(u32), None }
/// Onboarding requirements for a worker type in a state, given the employer's employee count.
pub fn onboarding_requirements(worker_type: WorkerType, state: &str, employee_count: u32) -> Vec<Requirement>
pub fn due_date(rule: DueRule, start: NaiveDate) -> Option<NaiveDate>
```
`onboarding_requirements`:
- employee, any state: `personal_info` (form, worker, BeforeStart), `emergency_contact` (form, worker, OnStart),
  `w4` (form `w4`, worker, OnStart), `i9_section1` (form `i9_section1`, worker, OnStart),
  `i9_section2` (employer, BusinessDaysAfterStart(3)), `direct_deposit` (form, worker, OnStart, required false),
  `new_hire_report` (employer, DaysAfterStart(state days), only when the state has a value).
- employee in GA: add `g4` (form `g4`, worker, OnStart). If `everify_required`: `everify` (employer,
  BusinessDaysAfterStart(3)).
- contractor: `personal_info`, `w9` (form `w9`, worker, BeforeStart), `direct_deposit` (required false),
  `certificate_of_insurance` (upload, worker, None, required false).
Keys are stable identifiers; WP-211 relies on them.

## API (`routes/rules.rs`, permission `OrgRead`)
- `GET /rules/minimum-wage?state=FL&date=2026-10-01` → `MinimumWage` JSON (date defaults to today UTC).
- `GET /rules/onboarding?worker_type=employee&state=GA&employee_count=12` → `[Requirement]`.
- `GET /rules/jurisdictions` → the three parsed files (for display).

## Tests (minimum)
Table tests: FL wage on 2026-09-29 is 1400, on 2026-09-30 is 1500; GA → federal 725; tipped FL 2026-10-01 is 1198;
`i9_section2_due` for every weekday start; `new_hire_report_due` FL/GA; `everify_required` GA 10→false, 11→true,
FL 24→false, 25→true; requirement keys per (type, state). The three JSON files parse. One HTTP test per route.

## Done when
`cargo test --workspace && cargo clippy --workspace -- -D warnings` pass.
