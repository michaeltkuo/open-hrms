# WP-304: Scheduling conflict checks and minor-worker limits (SCH-8, SCH-15)

Read `../v0.3-v0.5-design.md` and `WP-302-scheduling.md` (merged). No migration.

## Files you own
- `crates/core/src/conflicts.rs`, `crates/store/src/conflicts.rs`
- `crates/store/src/scheduling.rs`: **only** add the call `conflicts::check_assignment(...)` in `assign` and `assign_in_tx`
  and return its warnings in the response (add `warnings: Vec<ConflictWarning>` to the assign result type)

## Core (pure)
```rust
pub enum Severity { Block, Warn }
pub enum ConflictKind { DoubleBooked, TooLittleRest /* < 8 h between shifts */, ProjectedOvertime /* week > 40h for non-exempt employee */,
    TimeOff /* approved time off overlaps */, MinorHours, MinorTimeOfDay, MinorSchoolDay }
pub struct ConflictWarning { pub kind: ConflictKind, pub severity: Severity, pub message: String }
pub struct Candidate { pub shift: (DateTime<Utc>, DateTime<Utc>), pub tz: String, pub worker_type: WorkerType,
    pub flsa: Option<FlsaStatus>, pub age_years: Option<u32>, pub state: String,
    pub other_shifts: Vec<(DateTime<Utc>, DateTime<Utc>)>, pub time_off: Vec<(NaiveDate, NaiveDate)> }
pub fn check(c: &Candidate) -> Vec<ConflictWarning>
```
- DoubleBooked (Block): overlaps another assigned shift. TooLittleRest (Warn). ProjectedOvertime (Warn): Σ shift minutes
  in the Sunday workweek incl. this one > 2400 for a non-exempt employee. TimeOff (Block).
- Minors (federal FLSA, 29 CFR 570.35, ages 14–15; Florida Stat. 450.081 for 16–17): age 14–15: max 3 h on a school day,
  18 h in a school week, 8 h non-school day, 40 h non-school week, only 7 am–7 pm (9 pm June 1–Labor Day) → `MinorHours`/
  `MinorTimeOfDay` Block. FL 16–17: not before 6:30 am or after 11 pm before a school day, max 8 h on a school day, 30 h
  in a school week → Block. v0.3 treats Mon–Fri outside June 1–Aug 15 as school days and says so in the message (Warn
  `MinorSchoolDay` reminding to confirm the school calendar). GA: federal only. Under 14 → Block "too young".
- Age from date of birth is sensitive: the store reads DOB with `store.crypto` **without** an audit row and passes only
  `age_years` (never the DOB) to core. Document this.

## Store
`pub async fn check_assignment(tx, org, shift_id, worker_id) -> Result<Vec<ConflictWarning>>` gathers the inputs
(other assigned shifts ±7 days, approved time off from `time_off_requests` if that table exists — ignore a missing-table
error — worker type, flsa, location state/tz, age). Any `Block` → `Error::Validation` on `worker_id` with the messages;
returns the `Warn`s otherwise.

## Tests
Core table: overlap, rest, OT projection, 15-year-old 4 h school day, 15-year-old 8 pm in October vs July, FL 17-year-old
midnight before school day, under 14. Store: assigning a double-booked worker → 422; warnings returned for OT.

## Done when
`cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings` pass.
