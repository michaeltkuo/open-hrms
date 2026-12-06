# WP-406: Export profiles and the pay-entry worksheet (PRL-4)

Read `../v0.3-v0.5-design.md`, `WP-404-pay-runs.md` (merged), and the Patriot note in `docs/PRD.md` §6.8. Migration **0031**.

## Files you own
- `crates/core/src/exports.rs`, `crates/store/src/exports.rs`, `crates/api/src/routes/exports.rs`,
  `crates/store/migrations/0031_exports.sql`

## Model
```rust
pub enum Column { WorkerName, LegalLastName, LegalFirstName, EmployeeType, Email, ExternalId /* custom field "payroll_id" */,
    EarningCode, EarningName, Hours /* decimal 2 places */, Rate, Amount, PeriodStart, PeriodEnd, PayDate, Role, Memo }
pub struct ColumnSpec { pub column: Column, pub header: String }
pub enum Granularity { LinePerEarning /* one row per worker per earning code */, RowPerWorker /* earning codes become columns */ }
pub struct ExportProfile { id, organization_id, name, columns: Vec<ColumnSpec>, granularity, earning_codes: BTreeMap<EarningType, String>,
    include_contractors: bool, date_format: String, builtin: bool, created_at, updated_at }
pub fn builtin_profiles() -> Vec<ExportProfile>   // "generic_csv" (LinePerEarning), "patriot_pay_entry" (RowPerWorker; codes Regular→"Hourly", Overtime→"Overtime", Salary→"Salary", Bonus→"Bonus", Commission→"Commission", Reimbursement→"Reimbursement", TimeOffPaid→"PTO", Holiday→"Holiday", others→"Other"; marked "best guess, check against your Patriot pay entry screen")
pub fn render_csv(profile: &ExportProfile, rows: &[ExportRow]) -> String       // RFC 4180 quoting; CRLF
/// Printable HTML worksheet: one block per worker in last-name order, earning lines with hours/rate/amount, a checkbox
/// "entered", and run totals; uses `templates::html_page`.
pub fn render_worksheet_html(run_title: &str, rows: &[ExportRow]) -> String
pub struct ExportRow { /* worker identity fields + one PayLineOut + period/pay dates */ }
```
Hours print as decimal with 2 places from minutes (e.g. 450 → "7.50"); amounts "1234.56" (no $) in CSV, "$1,234.56" in HTML.
Store: profiles CRUD (`PayManage`; builtins read-only, listed first), `export_run(run_id, profile_id) -> (filename, content_type, bytes)`
(run must be locked; marks the run exported via `pay_runs::mark_exported_in_tx`; audits "export"), `worksheet(run_id) -> html`.

## API
`GET/POST /export-profiles` · `GET/PATCH /export-profiles/{id}` · `GET /pay-runs/{id}/export?profile_id=` (file download) ·
`GET /pay-runs/{id}/worksheet` (text/html).

## Tests
CSV quoting (comma, quote, newline in a name); RowPerWorker pivot; hours formatting; unlocked run → 409; export marks exported;
worksheet contains every worker and the total.

## Done when
`cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings` pass.
