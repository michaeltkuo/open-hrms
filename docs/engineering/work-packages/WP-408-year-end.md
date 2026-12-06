# WP-408: Year-end center and 1099-NEC export (DOC-3, DOC-4, DOC-5, RPT-4)

Read `../v0.3-v0.5-design.md`, `WP-404`, `WP-407` (merged). Migration **0033**.

## Files you own
- `crates/core/src/year_end.rs`, `crates/store/src/year_end.rs`, `crates/api/src/routes/year_end.rs`,
  `crates/store/migrations/0033_year_end.sql`
- `crates/core/rules/federal.json`: add `"nec_1099_threshold": [{"tax_year": 2025, "cents": 60000, "source": "26 U.S.C. 6041A (pre-2026)"},
  {"tax_year": 2026, "cents": 200000, "source": "One Big Beautiful Bill Act §70433; indexed after 2026"}]` and add the
  2026 value to the file's `verify` list; add `pub fn nec_1099_threshold(tax_year) -> Cents` to `crates/core/src/rules.rs`
  (append only).

## Model
```rust
pub enum FormKind { W2, Nec1099 }
pub enum FormStatus { NotStarted, DataReady, Filed, Delivered, Corrected }
pub struct YearEndForm { id, organization_id, tax_year: i32, legal_employer_id, worker_id, kind, status,
    box1_or_wages: Cents /* 1099: nonemployee comp; W-2: gross from locked pay runs (informational, provider files W-2) */,
    document_id: Option<Uuid> /* filed PDF */, notes, updated_by, created_at, updated_at }
```
## Store (`PayManage` write, `PayRead` read; worker reads own + document)
- `prepare(year, legal_employer_id)`: upsert a form per worker: employees with locked-run gross in the year → W2
  (amount = Σ gross of locked runs whose pay_date is in the year; reimbursement lines excluded); contractors with
  reportable payments (`contractor_payments::totals_by_worker`) ≥ threshold → Nec1099 `data_ready`; below threshold →
  listed with `not_started` and note "below threshold". Missing TIN (`worker_sensitive.tin_enc IS NULL`, query without
  decrypting) → note "missing TIN" and keep `not_started`.
- `set_status(id, status, document_id?)`: attaching a document makes it visible to the worker (document must be the
  worker's, category tax_form). Notify the worker on `delivered`.
- `export_1099_csv(year, legal_employer_id)` (human with `SensitiveRead`): CSV for filing services: payer name, payer
  EIN, payer address, recipient name, recipient TIN (decrypted), TIN type, recipient address, box 1 amount ("1234.56").
  Audits "export_1099" without TINs.
- `summary(year)`: counts by kind and status; YTD totals by worker (RPT-4).

## API
`POST /year-end/{year}/prepare {"legal_employer_id"}` · `GET /year-end/{year}?legal_employer_id` · `PATCH /year-end/forms/{id}` ·
`GET /year-end/{year}/1099-nec.csv?legal_employer_id` · `GET /me/tax-forms`.

## Tests
threshold 2025 vs 2026; card payments excluded; W-2 sums locked runs only; missing TIN note; CSV export needs
SensitiveRead and a human; worker sees own delivered form.

## Done when
`cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings` pass.
