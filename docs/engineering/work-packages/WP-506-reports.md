# WP-506: Reports and the audit export (RPT-1..8)

Read `../v0.3-v0.5-design.md`. No migration. Reads other modules' tables with SQL (all merged before this WP).

## Files you own
- `crates/core/src/reports.rs`, `crates/store/src/reports.rs`, `crates/api/src/routes/reports.rs`

## Reports (`ReportsRead`; each returns `{columns: [...], rows: [[...]]}` JSON, and CSV with `?format=csv`)
- `hours`: hours and gross by worker / role / location / event / period (`group_by` param), from locked pay run lines and
  approved time entries (RPT-1).
- `labor-cost`: per event: scheduled cost (shift minutes × resolved rate) vs actual (pay run lines whose source ids are the
  event's shifts' time entries) (RPT-2).
- `overtime`: OT minutes and premium by worker and week (RPT-3).
- `ytd-earnings`: year-to-date gross for W-2 and 1099 separately (RPT-4).
- `onboarding`: open checklists, overdue tasks; missing/expiring documents (RPT-5).
- `headcount`: active headcount by month end, hires and terminations (from personnel actions), turnover % =
  terminations ÷ average headcount (RPT-6).
- **Audit export** (RPT-8, `ReportsRead` + `AuditRead`, human): `GET /reports/audit-export?worker_id&from&to` → a ZIP?
  No new crates: return one JSON document with sections time_entries (+revisions), timesheets (+approvals), pay run lines,
  agreements, personnel actions, and audit log rows for that worker in range. Audits "audit_export".
CSV via `exports::render_csv`-style quoting (write a small private helper; don't depend on WP-406 internals).

## API
`GET /reports/{name}?from&to&group_by&format` · `GET /reports/audit-export?...`.

## Tests
each report against a small fixture; CSV quoting; permissions; audit export contains each section.

## Done when
`cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings` pass.
