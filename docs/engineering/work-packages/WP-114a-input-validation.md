# WP-114a: Input validation (core)

Findings F12, F13 in `../findings/2026-12-v0.1-trial.md`. Runs after WP-113 is merged.
Core-only, so it can run beside WP-114b and WP-115.

## Files you own
- `crates/core/src/validate.rs`, `crates/core/src/serde_util.rs`
- every input struct and validator in `crates/core/src/{organization,roles,departments,workers,custom_fields,personnel_actions}.rs`
- `crates/store/src/users.rs`: `NewUser` attributes only
- Test modules (`#[cfg(test)]` blocks) anywhere under `crates/`, **only** to fix tests that send fields
  which no longer exist or invalid values. Never weaken an assertion.

## 1. Unknown fields are rejected (F13)
Add `#[serde(deny_unknown_fields)]` to every `Deserialize` input struct in core: every `New*`, `Update*`,
`EmploymentChange`, `NewPersonnelAction`, `DecisionInput`, `SensitiveData` / `SensitivePatch`, filter structs
used as query strings (`WorkerFilter` and any `*Filter`), and `NewUser`.

## 2. Text normalization (F12)
In `serde_util.rs` add two deserializers and use them on every optional text input field:
```rust
/// Option<String>: trims; "" (after trim) becomes None.
pub fn trimmed_opt<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error>
/// Option<Option<String>> for PATCH: absent = None, null or "" = Some(None), text = Some(Some(trimmed)).
pub fn trimmed_double_opt<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Option<String>>, D::Error>
```
Use `#[serde(default, deserialize_with = "...")]`. Required `String` fields: the validator trims before checking
(`Validator::required` must treat whitespace-only as empty).

## 3. Validator rules (F12)
In `validate.rs`:
- `required` / `optional` also reject any control character (`c.is_control()`, includes NUL):
  message `"contains control characters"`.
- `looks_like_email`: exactly one `@`; non-empty local part; domain has a `.`, no leading/trailing `.`;
  no whitespace; max 254 chars. Table test incl. `a@b@example.com` (bad), `a@b` (bad), `x.y@ex.co` (good).
- New `pub fn date(&mut self, field: &str, d: NaiveDate)`: year must be 1900..=2100, message
  `"must be between 1900 and 2100"`. Call it for every date input (start/end, effective, DOB, etc.).
- New `pub fn money(&mut self, field: &str, c: Cents)`: 0..=100_000_000 (i.e. $1,000,000.00), message
  `"must be between 0 and 1,000,000.00"`. Use for `default_rate` and every other money input.
- New `pub fn url(&mut self, field: &str, s: &str)`: starts with `http://` or `https://` and has a non-empty
  host containing a `.` or equal to `localhost`. Use for custom field `link` values.

## 4. Field-specific (F12)
- `UpdateCustomFieldDef.help_text` (and every other nullable text in Update structs) uses `trimmed_double_opt`,
  so `null` clears.
- Custom field `key` must not equal a built-in field of its entity. For `worker`: every field name of `Worker`
  (`id`, `email`, `status`, ...). Message on `key`: `"is a built-in field"`.
- Custom field `position` (if present) ≥ 0.
- Token name (`users.rs` `create_token` input, if it has a struct in core; otherwise WP-114b handles it).

## Tests
Table tests in `validate.rs` and `serde_util.rs`; one test per struct family showing an unknown field fails to
deserialize (`serde_json::from_value::<NewWorker>(json!({... "salary": 1}))` is `Err`).

## Done when
`cargo test --workspace && cargo clippy --workspace -- -D warnings` pass.
