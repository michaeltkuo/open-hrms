# WP-507: Compliance dashboard (RPT-9)

Read `../v0.3-v0.5-design.md`. No migration. Reads onboarding, documents, training, policies, offboarding tables.

## Files you own
- `crates/core/src/compliance.rs`, `crates/store/src/compliance.rs`, `crates/api/src/routes/compliance.rs`

## Items (`OnboardingRead` or `ReportsRead`; each item: kind, severity (overdue|due_soon|info), worker, due date, link)
- I-9 Section 2 not done by its due date; I-9 Section 1 missing on/after start.
- New-hire report not done by due date (per state).
- E-Verify task open where required.
- Work authorization expiring within 90 days (from `i9_section1` answers' `work_authorization_expires`: decrypt in store
  without exposing the value; item shows only the date).
- Certifications expired/expiring (training standing).
- Required policies unacknowledged for > 14 days after publish.
- Documents expiring within 30 days (certificate of insurance etc.).
- Offboarding tasks overdue (e.g. GA separation notice).
`GET /compliance` → `{counts: {overdue, due_soon}, items: [...]}` sorted overdue first then by date. `?format=csv`.
Daily digest: `send_digest(store, org, today) -> usize` notifies `OnboardingManage` holders when there are overdue items
(once per day) — orchestrator wires it.

## Tests
fixture with one item of each kind; sorting; digest once per day; permissions.

## Done when
`cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings` pass.
