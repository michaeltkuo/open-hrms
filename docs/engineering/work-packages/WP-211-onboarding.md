# WP-211: Onboarding checklists and forms (§6.5)

Read `../v0.2-design.md` first. Tables `onboarding_checklists`, `onboarding_tasks` (migration 0018).
Uses `hrms_core::rules` (WP-201), documents (WP-206), policies table (WP-212), `notify` (scaffold).

## Files you own
- `crates/core/src/onboarding.rs`, `crates/core/src/forms.rs`, `crates/store/src/onboarding.rs`,
  `crates/api/src/routes/onboarding.rs`

## Forms (`forms.rs`, pure)
A form is a list of field definitions; answers are a JSON object validated against it.
```rust
pub enum FieldKind { Text, Date, Choice(&'static [&'static str]), Money, Integer, Bool, Ssn }
pub struct FormField { pub key: &'static str, pub label: &'static str, pub kind: FieldKind, pub required: bool, pub help: &'static str }
pub struct FormDef { pub key: &'static str, pub title: &'static str, pub fields: &'static [FormField], pub attestation: Option<&'static str> }
pub fn form(key: &str) -> Option<&'static FormDef>
pub fn all_forms() -> &'static [FormDef]
pub fn validate_answers(def: &FormDef, answers: &serde_json::Map<String, Value>) -> Result<()>  // unknown keys fail; Money is integer cents
```
Forms (keys fixed; content is a data-entry record for the admin to key into Patriot, not a filed government form):
- `personal_info`: legal_first_name, legal_last_name, preferred_name?, phone, address_line1, address_line2?, city, state, postal_code.
- `emergency_contact`: name, relationship, phone, email?.
- `w4` (2020+ W-4): filing_status Choice[single, married_jointly, head_of_household], multiple_jobs Bool,
  dependents_amount Money, other_income Money, deductions Money, extra_withholding Money, exempt Bool;
  attestation "Under penalties of perjury, I declare that this certificate, to the best of my knowledge and belief, is true, correct, and complete."
- `g4` (Georgia): marital_status Choice[single, married_filing_joint_both_working, married_filing_joint_one_working,
  married_filing_separate, head_of_household], dependent_allowances Integer, additional_allowances Integer,
  additional_withholding Money, exempt Bool; same attestation.
- `w9`: name, business_name?, tax_classification Choice[individual, c_corporation, s_corporation, partnership,
  trust_estate, llc_c, llc_s, llc_p, other], address_line1, city, state, postal_code, exempt_payee_code?;
  attestation "Under penalties of perjury, I certify that the number shown on this form is my correct taxpayer identification number and that I am not subject to backup withholding."
- `i9_section1`: last_name, first_name, middle_initial?, other_last_names?, address_line1, city, state, postal_code,
  date_of_birth Date, email?, phone?, citizenship Choice[citizen, noncitizen_national, permanent_resident, authorized_alien],
  uscis_number?, work_authorization_expires Date?; attestation "I am aware that federal law provides for imprisonment and/or fines for false statements, or the use of false documents, in connection with the completion of this form. I attest, under penalty of perjury, that this information is true and correct."
- `direct_deposit`: bank_routing (9 digits, ABA checksum via `hrms_core::workers::aba_checksum_ok`), bank_account (4..=17 digits), account_type Choice[checking, savings].
- `i9_section2` (employer): document_title, issuing_authority, document_number, expiration_date Date?, first_day_of_employment Date, reviewer_name.
- `everify` (employer): case_number, result Choice[employment_authorized, tentative_nonconfirmation, final_nonconfirmation, closed].
- `new_hire_report` (employer): submitted_on Date, confirmation?.
Tax ID is never collected on a form: SSN/TIN stays in the sensitive store (the portal asks for it separately).

## Generation
```rust
/// OnboardingManage. Refuses (Conflict) if the worker has an open checklist. Inside its own tx.
pub async fn generate_checklist(store, actor, worker_id, start_date: NaiveDate) -> Result<Checklist>
/// For offers (WP-210): same, inside the caller's tx.
pub async fn generate_checklist_in_tx(store: &Store, tx: &mut Tx, actor: &Actor, worker_id: Uuid, start_date: NaiveDate) -> Result<Checklist>
```
State = the home location's state (no location → the legal employer's address state). Employee count = workers of
type employee with status active/inactive in the organization. Tasks, in order:
1. one per `rules::onboarding_requirements(worker_type, state, count)` → kind form (`form_key` = requirement
   form_key, or the requirement key for employer tasks), upload, or employer; due = `rules::due_date`; `source` =
   requirement source.
2. one `acknowledgement` task per **published** policy with `required_at_onboarding = 1` whose `worker_types`
   contains the worker's type (`policy_id` set, assignee worker, due = start date).
Notify the worker's user if one exists ("Your onboarding checklist is ready", link "/me/onboarding").

## Completing tasks
```rust
#[serde(deny_unknown_fields)] pub struct CompleteTask { pub answers: Option<Map<String, Value>>, pub document_id: Option<Uuid>,
    pub attest: Option<bool>, pub note: Option<String> }
pub async fn complete_task(store, actor, task_id, input: CompleteTask) -> Result<Task>
pub async fn waive_task(store, actor, task_id, note: String) -> Result<Task>   // OnboardingManage; note required
pub async fn add_task(store, actor, checklist_id, title, assignee, due_date, required) -> Result<Task>  // kind custom
pub async fn get_task_answers(store, actor, task_id) -> Result<Map<String, Value>>   // decrypted
pub async fn get_checklist(store, actor, worker_id) -> Result<Option<Checklist>>     // latest
pub async fn list_open(store, actor) -> Result<Vec<ChecklistSummary>>   // worker name, start, done/total, overdue count
pub async fn send_overdue_reminders(store, organization_id, today) -> Result<usize>   // system; one notification per worker per day max
```
Who may complete: assignee `worker` → the worker themself (human) or `OnboardingManage`; assignee `employer` →
`OnboardingManage` only. Kind rules: `form` needs `answers` valid for the form and `attest: true` when the form has an
attestation; answers are stored encrypted (`store.crypto`, JSON). `upload` needs `document_id` of a document for this
worker. `acknowledgement` can only be completed by the policies module (return Validation "acknowledge the policy").
`direct_deposit` also writes bank details via `workers::set_sensitive` (SensitivePatch with routing+account) as the
same actor, in the same flow. `personal_info` also updates the worker profile fields (names, phone, address) via
`workers::update_worker_profile`. When every required task is done or waived → checklist `complete`, notify
`OnboardingManage` holders ("Onboarding complete for <name>").
Reads: `OnboardingRead`, or self. Answers: self (human), or `OnboardingManage` + human for employer-side review;
`i9_section1` answers also need `ConfidentialAccess` unless self. Audit completion without answers
(`{task_id, key, status}`).

## New-hire report export
`GET /onboarding/new-hire-report?state=FL&from=2026-01-01&to=2026-12-31` (needs `OnboardingManage` and `SensitiveRead`,
human): CSV with header `employee_first_name,employee_last_name,ssn,address_line1,city,state,postal_code,date_of_birth,hire_date,employer_name,employer_ein,employer_address`
for employees whose start_date is in range and whose home state is `state`.

## API
`POST /workers/{id}/onboarding {"start_date"}` (201) · `GET /workers/{id}/onboarding` · `GET /onboarding` ·
`POST /onboarding/{checklist_id}/tasks` · `POST /onboarding-tasks/{id}/complete` · `POST /onboarding-tasks/{id}/waive` ·
`GET /onboarding-tasks/{id}/answers` · `GET /forms` (all form definitions as JSON, any signed-in user) ·
`GET /me/onboarding` · new-hire report above.

## Tests (minimum)
Generation: FL employee gets w4, i9_section1, i9_section2 (due = 3 business days), new_hire_report (due +20), no g4;
GA employee gets g4 and new_hire_report +10; GA with 11 employees gets everify; contractor gets w9 and no i9; a
required-at-onboarding policy adds an acknowledgement task. Completion: worker completes w4 with attest; missing
attest → 422; worker can't complete i9_section2 (403); direct_deposit sets bank details (check via get_sensitive);
all done → complete + notification; waive needs note; answers encrypted at rest (raw column isn't JSON).
Report CSV for FL range.

## Done when
`cargo test --workspace && cargo clippy --workspace -- -D warnings` pass.
