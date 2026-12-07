//! Time off: types, accrual policies, holidays and balance rules (PRD PTO-1, PTO-2, PTO-4; WP-401).
//!
//! Pure rules and entity shapes only. Storage, permissions and the balance ledger live in
//! `hrms_store::time_off`. Balances are never stored as a number: they are the sum of ledger
//! entries, so every change is traceable (PTO-4).
use chrono::{DateTime, Datelike, Days, NaiveDate, Utc, Weekday};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::Result;
use crate::serde_util::double_option;
use crate::time::Minutes;
use crate::validate::Validator;
use crate::workers::WorkerType;

/// A kind of time off (vacation, sick, holiday pay). `code` is unique per organization.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimeOffType {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub name: String,
    /// Short unique code such as "VAC" or "SICK". Uppercase letters, digits and underscores.
    pub code: String,
    /// Whether time taken of this type is paid.
    pub paid: bool,
    /// Whether the type keeps a balance in the ledger (false for e.g. unlimited unpaid leave).
    pub tracks_balance: bool,
    pub active: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct NewTimeOffType {
    pub name: String,
    pub code: String,
    #[serde(default = "yes")]
    pub paid: bool,
    #[serde(default = "yes")]
    pub tracks_balance: bool,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct UpdateTimeOffType {
    pub name: Option<String>,
    pub paid: Option<bool>,
    pub tracks_balance: Option<bool>,
    pub active: Option<bool>,
}

fn yes() -> bool {
    true
}

/// How a policy earns balance. Serialized as `{"method": "...", ...}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "method", rename_all = "snake_case")]
pub enum AccrualMethod {
    /// Earns `minutes_per_hour_worked` minutes for every hour worked, e.g. 1 hour per 30 worked = 2.
    PerHourWorked { minutes_per_hour_worked: i64 },
    /// Earns a fixed amount for each pay period in which the worker worked.
    PerPayPeriod { minutes: i64 },
    /// Grants a fixed amount once a year on the given month and day.
    AnnualGrant {
        minutes: i64,
        grant_month: u32,
        grant_day: u32,
    },
    /// No accrual; balance comes only from grants and manual adjustments.
    None,
}

/// A rule that gives workers of some types and locations a balance of one type.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimeOffPolicy {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub type_id: Uuid,
    pub name: String,
    pub worker_types: Vec<WorkerType>,
    /// Work locations this policy covers. Empty means every location.
    pub location_ids: Vec<Uuid>,
    pub accrual: AccrualMethod,
    /// Largest balance the policy lets a worker reach. `None` means no cap.
    pub cap_minutes: Option<i64>,
    /// Balance kept at year end. The rest expires. `None` means no expiry.
    pub carryover_minutes: Option<i64>,
    /// Days after the start date before accrual begins.
    pub waiting_days: i32,
    pub active: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct NewTimeOffPolicy {
    pub type_id: Uuid,
    pub name: String,
    pub worker_types: Vec<WorkerType>,
    #[serde(default)]
    pub location_ids: Vec<Uuid>,
    pub accrual: AccrualMethod,
    #[serde(default)]
    pub cap_minutes: Option<i64>,
    #[serde(default)]
    pub carryover_minutes: Option<i64>,
    #[serde(default)]
    pub waiting_days: i32,
}

/// Nullable fields use `Option<Option<T>>`: absent keeps the value, `null` clears it.
#[derive(Debug, Clone, Deserialize, Default)]
pub struct UpdateTimeOffPolicy {
    pub name: Option<String>,
    pub worker_types: Option<Vec<WorkerType>>,
    pub location_ids: Option<Vec<Uuid>>,
    pub accrual: Option<AccrualMethod>,
    #[serde(default, deserialize_with = "double_option")]
    pub cap_minutes: Option<Option<i64>>,
    #[serde(default, deserialize_with = "double_option")]
    pub carryover_minutes: Option<Option<i64>>,
    pub waiting_days: Option<i32>,
    pub active: Option<bool>,
}

/// A non-working day. `legal_employer_id` of `None` applies to every employer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Holiday {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub legal_employer_id: Option<Uuid>,
    pub date: NaiveDate,
    pub name: String,
    pub paid: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct NewHoliday {
    #[serde(default)]
    pub legal_employer_id: Option<Uuid>,
    pub date: NaiveDate,
    pub name: String,
    #[serde(default = "yes")]
    pub paid: bool,
}

/// Why a ledger entry exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LedgerKind {
    /// Earned by a pay period (per-hour or per-period accrual).
    Accrual,
    /// Granted on an annual date.
    Grant,
    /// Taken by an approved request. Negative minutes.
    Used,
    /// Manual correction by HR. Note required.
    Adjustment,
    /// Carried into a new year. Reserved for year-end reporting.
    Carryover,
    /// Removed at year end because it exceeded the carryover limit. Negative minutes.
    Expired,
}

impl LedgerKind {
    pub fn as_str(self) -> &'static str {
        match self {
            LedgerKind::Accrual => "accrual",
            LedgerKind::Grant => "grant",
            LedgerKind::Used => "used",
            LedgerKind::Adjustment => "adjustment",
            LedgerKind::Carryover => "carryover",
            LedgerKind::Expired => "expired",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "accrual" => LedgerKind::Accrual,
            "grant" => LedgerKind::Grant,
            "used" => LedgerKind::Used,
            "adjustment" => LedgerKind::Adjustment,
            "carryover" => LedgerKind::Carryover,
            "expired" => LedgerKind::Expired,
            _ => return None,
        })
    }
}

/// One line of the balance ledger. Balance = sum of `minutes` up to a date.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LedgerEntry {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub worker_id: Uuid,
    pub type_id: Uuid,
    pub date: NaiveDate,
    /// Positive adds to the balance, negative uses it.
    pub minutes: i64,
    pub kind: LedgerKind,
    /// Machine reference, e.g. "policy:<id>:2026-06-30" or a time-off request id.
    pub reference: Option<String>,
    pub note: Option<String>,
    pub created_by: Uuid,
    pub created_at: DateTime<Utc>,
}

/// Input for `adjust_balance`. `note` is required so every manual change explains itself.
#[derive(Debug, Clone, Deserialize)]
pub struct AdjustBalance {
    pub type_id: Uuid,
    /// Non-zero. Positive grants time, negative removes it.
    pub minutes: i64,
    pub note: String,
}

/// One row of a worker's balance summary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TypeBalance {
    #[serde(rename = "type")]
    pub time_off_type: TimeOffType,
    pub balance_minutes: i64,
}

/// Minutes earned for `worked` minutes under `method`, limited so the balance does not exceed `cap`.
///
/// `PerHourWorked` earns `worked_hours * minutes_per_hour_worked` (rounded down). `PerPayPeriod`
/// earns its fixed amount when any time was worked. `AnnualGrant` and `None` never accrue here;
/// annual grants run through `run_annual_grants`. The result is never negative.
pub fn accrue_for_hours(
    method: &AccrualMethod,
    worked: Minutes,
    balance: i64,
    cap: Option<i64>,
) -> i64 {
    let earned = match *method {
        AccrualMethod::PerHourWorked {
            minutes_per_hour_worked,
        } => (worked.0.max(0) * minutes_per_hour_worked) / 60,
        AccrualMethod::PerPayPeriod { minutes } => {
            if worked.0 > 0 {
                minutes
            } else {
                0
            }
        }
        AccrualMethod::AnnualGrant { .. } | AccrualMethod::None => 0,
    };
    let room = match cap {
        Some(c) => (c - balance).max(0),
        None => i64::MAX,
    };
    earned.min(room).max(0)
}

/// Minutes that expire at year end: the part of `balance` above `carryover`. `None` carries everything.
pub fn year_end_carryover(balance: i64, carryover: Option<i64>) -> i64 {
    match carryover {
        None => 0,
        Some(keep) => (balance - keep.max(0)).max(0),
    }
}

/// Whether a policy applies to a worker: active, worker type listed, and home location covered
/// (an empty location list covers everyone).
pub fn policies_for(
    policies: &[TimeOffPolicy],
    worker_type: WorkerType,
    home_location_id: Option<Uuid>,
) -> Vec<&TimeOffPolicy> {
    policies
        .iter()
        .filter(|p| {
            p.active
                && p.worker_types.contains(&worker_type)
                && (p.location_ids.is_empty()
                    || home_location_id.is_some_and(|h| p.location_ids.contains(&h)))
        })
        .collect()
}

/// Whether accrual has started on `on`: the worker has a start date and `waiting_days` have passed since it.
pub fn accrual_started(start_date: Option<NaiveDate>, waiting_days: i32, on: NaiveDate) -> bool {
    start_date
        .and_then(|s| s.checked_add_days(Days::new(waiting_days.max(0) as u64)))
        .is_some_and(|eligible| on >= eligible)
}

/// The US federal holidays for `year` as (observed date, name). Eleven entries, sorted by date.
///
/// Fixed-date holidays on a Saturday are observed the Friday before and on a Sunday the Monday
/// after. A New Year's Day that falls on a Saturday is observed on the prior December 31.
pub fn us_federal_holidays(year: i32) -> Vec<(NaiveDate, &'static str)> {
    let fixed = |m: u32, d: u32, name: &'static str| {
        NaiveDate::from_ymd_opt(year, m, d).map(|day| (observed(day), name))
    };
    let mut out: Vec<(NaiveDate, &'static str)> = [
        fixed(1, 1, "New Year's Day"),
        nth_weekday(year, 1, Weekday::Mon, 3).map(|d| (d, "Martin Luther King Jr. Day")),
        nth_weekday(year, 2, Weekday::Mon, 3).map(|d| (d, "Washington's Birthday")),
        last_weekday(year, 5, Weekday::Mon).map(|d| (d, "Memorial Day")),
        fixed(6, 19, "Juneteenth National Independence Day"),
        fixed(7, 4, "Independence Day"),
        nth_weekday(year, 9, Weekday::Mon, 1).map(|d| (d, "Labor Day")),
        nth_weekday(year, 10, Weekday::Mon, 2).map(|d| (d, "Columbus Day")),
        fixed(11, 11, "Veterans Day"),
        nth_weekday(year, 11, Weekday::Thu, 4).map(|d| (d, "Thanksgiving Day")),
        fixed(12, 25, "Christmas Day"),
    ]
    .into_iter()
    .flatten()
    .collect();
    out.sort_by_key(|(d, _)| *d);
    out
}

/// Saturday → the Friday before, Sunday → the Monday after.
fn observed(d: NaiveDate) -> NaiveDate {
    match d.weekday() {
        Weekday::Sat => d.pred_opt().unwrap_or(d),
        Weekday::Sun => d.succ_opt().unwrap_or(d),
        _ => d,
    }
}

/// The `n`th (1-based) `wd` of `month`.
fn nth_weekday(year: i32, month: u32, wd: Weekday, n: u32) -> Option<NaiveDate> {
    let first = NaiveDate::from_ymd_opt(year, month, 1)?;
    let offset = (7 + wd.num_days_from_monday() - first.weekday().num_days_from_monday()) % 7;
    first.checked_add_days(Days::new((offset + 7 * (n - 1)) as u64))
}

/// The last `wd` of `month`.
fn last_weekday(year: i32, month: u32, wd: Weekday) -> Option<NaiveDate> {
    let (ny, nm) = if month == 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    };
    let last = NaiveDate::from_ymd_opt(ny, nm, 1)?.pred_opt()?;
    let back = (7 + last.weekday().num_days_from_monday() - wd.num_days_from_monday()) % 7;
    last.checked_sub_days(Days::new(back as u64))
}

/// Type codes: 2 to 16 characters, uppercase letters, digits and underscores, starting with a letter.
pub fn is_valid_type_code(s: &str) -> bool {
    let b = s.as_bytes();
    (2..=16).contains(&b.len())
        && b[0].is_ascii_uppercase()
        && b.iter()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || *c == b'_')
}

pub fn validate_new_time_off_type(input: &NewTimeOffType) -> Result<()> {
    let mut v = Validator::new();
    v.required("name", &input.name, 100);
    v.check(
        is_valid_type_code(&input.code),
        "code",
        "must be 2 to 16 uppercase letters, digits or underscores, starting with a letter",
    );
    v.finish()
}

pub fn validate_update_time_off_type(input: &UpdateTimeOffType) -> Result<()> {
    let mut v = Validator::new();
    if let Some(name) = &input.name {
        v.required("name", name, 100);
    }
    v.finish()
}

/// Checks an accrual method's numbers. Shared by policy create and update.
pub fn validate_accrual(v: &mut Validator, field: &str, a: &AccrualMethod) {
    match *a {
        AccrualMethod::PerHourWorked {
            minutes_per_hour_worked,
        } => v.check(
            (1..=60).contains(&minutes_per_hour_worked),
            &format!("{field}.minutes_per_hour_worked"),
            "must be between 1 and 60",
        ),
        AccrualMethod::PerPayPeriod { minutes } => v.check(
            minutes > 0,
            &format!("{field}.minutes"),
            "must be greater than 0",
        ),
        AccrualMethod::AnnualGrant {
            minutes,
            grant_month,
            grant_day,
        } => {
            v.check(
                minutes > 0,
                &format!("{field}.minutes"),
                "must be greater than 0",
            );
            v.check(
                (1..=12).contains(&grant_month),
                &format!("{field}.grant_month"),
                "must be 1 to 12",
            );
            // A leap year makes Feb 29 valid too.
            v.check(
                NaiveDate::from_ymd_opt(2024, grant_month, grant_day).is_some(),
                &format!("{field}.grant_day"),
                "must be a real day of that month",
            );
        }
        AccrualMethod::None => {}
    }
}

fn validate_policy_fields(
    v: &mut Validator,
    worker_types: Option<&[WorkerType]>,
    cap: Option<Option<i64>>,
    carryover: Option<Option<i64>>,
    waiting_days: Option<i32>,
) {
    if let Some(types) = worker_types {
        v.check(
            !types.is_empty(),
            "worker_types",
            "must list at least one worker type",
        );
        let mut seen = types.to_vec();
        seen.sort_by_key(|t| t.as_str());
        seen.dedup();
        v.check(
            seen.len() == types.len(),
            "worker_types",
            "must not repeat a worker type",
        );
    }
    if let Some(Some(c)) = cap {
        v.check(c > 0, "cap_minutes", "must be greater than 0");
    }
    if let Some(Some(c)) = carryover {
        v.check(c >= 0, "carryover_minutes", "must be 0 or more");
    }
    if let Some(w) = waiting_days {
        v.check(
            (0..=365).contains(&w),
            "waiting_days",
            "must be between 0 and 365",
        );
    }
}

pub fn validate_new_time_off_policy(input: &NewTimeOffPolicy) -> Result<()> {
    let mut v = Validator::new();
    v.required("name", &input.name, 100);
    validate_accrual(&mut v, "accrual", &input.accrual);
    validate_policy_fields(
        &mut v,
        Some(&input.worker_types),
        Some(input.cap_minutes),
        Some(input.carryover_minutes),
        Some(input.waiting_days),
    );
    v.finish()
}

pub fn validate_update_time_off_policy(input: &UpdateTimeOffPolicy) -> Result<()> {
    let mut v = Validator::new();
    if let Some(name) = &input.name {
        v.required("name", name, 100);
    }
    if let Some(a) = &input.accrual {
        validate_accrual(&mut v, "accrual", a);
    }
    validate_policy_fields(
        &mut v,
        input.worker_types.as_deref(),
        input.cap_minutes,
        input.carryover_minutes,
        input.waiting_days,
    );
    v.finish()
}

pub fn validate_new_holiday(input: &NewHoliday) -> Result<()> {
    let mut v = Validator::new();
    v.required("name", &input.name, 200);
    v.finish()
}

pub fn validate_adjust_balance(input: &AdjustBalance) -> Result<()> {
    let mut v = Validator::new();
    v.check(input.minutes != 0, "minutes", "must not be zero");
    v.required("note", &input.note, 500);
    v.finish()
}

/// Usage recorded against a balance must remove a positive amount.
pub fn validate_usage_minutes(minutes: i64) -> Result<()> {
    let mut v = Validator::new();
    v.check(minutes > 0, "minutes", "must be greater than 0");
    v.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Error;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    #[test]
    fn accrual_table() {
        let per_hour = AccrualMethod::PerHourWorked {
            minutes_per_hour_worked: 2,
        };
        let cases: &[(AccrualMethod, i64, i64, Option<i64>, i64)] = &[
            // 40 hours at 1 hour per 30 worked (2 minutes per hour) = 80 minutes.
            (per_hour, 40 * 60, 0, None, 80),
            // Cap: balance 60 with cap 70 only room for 10.
            (per_hour, 40 * 60, 60, Some(70), 10),
            // Already at or over the cap: nothing.
            (per_hour, 40 * 60, 70, Some(70), 0),
            (per_hour, 40 * 60, 90, Some(70), 0),
            // Rounds down: 29 minutes worked = 58/60 = 0.
            (per_hour, 29, 0, None, 0),
            (per_hour, 0, 0, None, 0),
            (
                AccrualMethod::PerPayPeriod { minutes: 240 },
                120,
                0,
                None,
                240,
            ),
            (AccrualMethod::PerPayPeriod { minutes: 240 }, 0, 0, None, 0),
            (
                AccrualMethod::PerPayPeriod { minutes: 240 },
                120,
                200,
                Some(300),
                100,
            ),
            (
                AccrualMethod::AnnualGrant {
                    minutes: 480,
                    grant_month: 1,
                    grant_day: 1,
                },
                9999,
                0,
                None,
                0,
            ),
            (AccrualMethod::None, 9999, 0, None, 0),
        ];
        for (method, worked, balance, cap, want) in cases {
            assert_eq!(
                accrue_for_hours(method, Minutes(*worked), *balance, *cap),
                *want,
                "{method:?} worked={worked} balance={balance} cap={cap:?}"
            );
        }
    }

    #[test]
    fn carryover_expires_only_the_excess() {
        assert_eq!(year_end_carryover(1000, Some(600)), 400);
        assert_eq!(year_end_carryover(600, Some(600)), 0);
        assert_eq!(year_end_carryover(300, Some(600)), 0);
        assert_eq!(year_end_carryover(-50, Some(600)), 0);
        assert_eq!(year_end_carryover(1000, None), 0);
        assert_eq!(year_end_carryover(1000, Some(-5)), 1000);
    }

    #[test]
    fn federal_holidays_2026() {
        let h = us_federal_holidays(2026);
        assert_eq!(h.len(), 11);
        let find = |name: &str| h.iter().find(|(_, n)| *n == name).unwrap().0;
        assert_eq!(find("New Year's Day"), d(2026, 1, 1));
        assert_eq!(find("Martin Luther King Jr. Day"), d(2026, 1, 19));
        assert_eq!(find("Washington's Birthday"), d(2026, 2, 16));
        assert_eq!(find("Memorial Day"), d(2026, 5, 25));
        // June 19, 2026 is a Friday.
        assert_eq!(find("Juneteenth National Independence Day"), d(2026, 6, 19));
        // July 4, 2026 is a Saturday, so it is observed Friday July 3.
        assert_eq!(find("Independence Day"), d(2026, 7, 3));
        assert_eq!(find("Labor Day"), d(2026, 9, 7));
        assert_eq!(find("Columbus Day"), d(2026, 10, 12));
        assert_eq!(find("Veterans Day"), d(2026, 11, 11));
        assert_eq!(find("Thanksgiving Day"), d(2026, 11, 26));
        assert_eq!(find("Christmas Day"), d(2026, 12, 25));
        assert!(h.windows(2).all(|w| w[0].0 <= w[1].0), "sorted by date");
    }

    #[test]
    fn federal_holidays_observance_edges() {
        // Sunday July 4, 2021 is observed Monday July 5.
        let h = us_federal_holidays(2021);
        assert!(h.contains(&(d(2021, 7, 5), "Independence Day")));
        // Saturday Dec 25, 2021 is observed Friday Dec 24.
        assert!(h.contains(&(d(2021, 12, 24), "Christmas Day")));
        // Saturday Jan 1, 2022 is observed Friday Dec 31, 2021.
        let h22 = us_federal_holidays(2022);
        assert!(h22.contains(&(d(2021, 12, 31), "New Year's Day")));
    }

    #[test]
    fn policy_matching_by_type_and_location() {
        let now = Utc::now();
        let loc = Uuid::from_u128(7);
        let other = Uuid::from_u128(8);
        let base =
            |worker_types: Vec<WorkerType>, location_ids: Vec<Uuid>, active: bool| TimeOffPolicy {
                id: Uuid::from_u128(1),
                organization_id: Uuid::nil(),
                type_id: Uuid::nil(),
                name: "p".into(),
                worker_types,
                location_ids,
                accrual: AccrualMethod::None,
                cap_minutes: None,
                carryover_minutes: None,
                waiting_days: 0,
                active,
                created_at: now,
                updated_at: now,
            };
        let policies = vec![
            base(vec![WorkerType::Employee], vec![], true),
            base(vec![WorkerType::Contractor], vec![], true),
            base(vec![WorkerType::Employee], vec![loc], true),
            base(vec![WorkerType::Employee], vec![], false),
        ];
        // Employee at loc: the all-locations policy and the loc policy; not the inactive one.
        assert_eq!(
            policies_for(&policies, WorkerType::Employee, Some(loc)).len(),
            2
        );
        // Employee at another location: only the all-locations policy.
        assert_eq!(
            policies_for(&policies, WorkerType::Employee, Some(other)).len(),
            1
        );
        // No home location: location-restricted policies do not apply.
        assert_eq!(policies_for(&policies, WorkerType::Employee, None).len(), 1);
        assert_eq!(
            policies_for(&policies, WorkerType::Contractor, None).len(),
            1
        );
    }

    #[test]
    fn waiting_period_counts_days_from_start() {
        let start = Some(d(2026, 3, 1));
        assert!(!accrual_started(start, 90, d(2026, 5, 29)));
        assert!(accrual_started(start, 90, d(2026, 5, 30)));
        assert!(accrual_started(start, 0, d(2026, 3, 1)));
        assert!(!accrual_started(None, 0, d(2026, 3, 1)));
    }

    #[test]
    fn type_codes() {
        assert!(is_valid_type_code("VAC"));
        assert!(is_valid_type_code("SICK_2"));
        assert!(!is_valid_type_code("V"));
        assert!(!is_valid_type_code("vac"));
        assert!(!is_valid_type_code("2VAC"));
        assert!(!is_valid_type_code("VAC-DAYS"));
        assert!(!is_valid_type_code("ABCDEFGHIJKLMNOPQ"));
    }

    #[test]
    fn bad_policy_lists_every_field() {
        let p = NewTimeOffPolicy {
            type_id: Uuid::nil(),
            name: " ".into(),
            worker_types: vec![WorkerType::Employee, WorkerType::Employee],
            location_ids: vec![],
            accrual: AccrualMethod::AnnualGrant {
                minutes: 0,
                grant_month: 13,
                grant_day: 31,
            },
            cap_minutes: Some(0),
            carryover_minutes: Some(-1),
            waiting_days: 400,
        };
        let Err(Error::Validation(errs)) = validate_new_time_off_policy(&p) else {
            panic!("expected validation errors")
        };
        let fields: Vec<_> = errs.iter().map(|e| e.field.as_str()).collect();
        assert_eq!(
            fields,
            [
                "name",
                "accrual.minutes",
                "accrual.grant_month",
                "accrual.grant_day",
                "worker_types",
                "cap_minutes",
                "carryover_minutes",
                "waiting_days",
            ]
        );
    }

    #[test]
    fn policy_accepts_valid_annual_grant_on_leap_day() {
        let p = NewTimeOffPolicy {
            type_id: Uuid::nil(),
            name: "Annual".into(),
            worker_types: vec![WorkerType::Employee],
            location_ids: vec![],
            accrual: AccrualMethod::AnnualGrant {
                minutes: 480,
                grant_month: 2,
                grant_day: 29,
            },
            cap_minutes: None,
            carryover_minutes: None,
            waiting_days: 0,
        };
        assert!(validate_new_time_off_policy(&p).is_ok());
        let bad_day = AccrualMethod::AnnualGrant {
            minutes: 480,
            grant_month: 2,
            grant_day: 30,
        };
        let mut v = Validator::new();
        validate_accrual(&mut v, "accrual", &bad_day);
        assert!(v.finish().is_err());
    }

    #[test]
    fn update_policy_null_clears_and_absent_keeps() {
        let clear: UpdateTimeOffPolicy = serde_json::from_str(r#"{"cap_minutes": null}"#).unwrap();
        assert_eq!(clear.cap_minutes, Some(None));
        let keep: UpdateTimeOffPolicy = serde_json::from_str("{}").unwrap();
        assert_eq!(keep.cap_minutes, None);
    }

    #[test]
    fn accrual_serializes_with_method_tag() {
        let json = serde_json::to_value(AccrualMethod::PerHourWorked {
            minutes_per_hour_worked: 2,
        })
        .unwrap();
        assert_eq!(json["method"], "per_hour_worked");
        assert_eq!(json["minutes_per_hour_worked"], 2);
        let none: AccrualMethod = serde_json::from_str(r#"{"method":"none"}"#).unwrap();
        assert_eq!(none, AccrualMethod::None);
    }

    #[test]
    fn adjustment_needs_note_and_non_zero_minutes() {
        let ok = AdjustBalance {
            type_id: Uuid::nil(),
            minutes: 60,
            note: "Carry-in from prior system".into(),
        };
        assert!(validate_adjust_balance(&ok).is_ok());
        let no_note = AdjustBalance {
            note: "  ".into(),
            ..ok.clone()
        };
        let Err(Error::Validation(errs)) = validate_adjust_balance(&no_note) else {
            panic!()
        };
        assert_eq!(errs[0].field, "note");
        let zero = AdjustBalance { minutes: 0, ..ok };
        assert!(validate_adjust_balance(&zero).is_err());
    }

    #[test]
    fn usage_must_be_positive() {
        assert!(validate_usage_minutes(480).is_ok());
        assert!(validate_usage_minutes(0).is_err());
        assert!(validate_usage_minutes(-60).is_err());
    }

    #[test]
    fn holiday_needs_name() {
        let h = NewHoliday {
            legal_employer_id: None,
            date: d(2026, 1, 1),
            name: "".into(),
            paid: true,
        };
        assert!(validate_new_holiday(&h).is_err());
    }
}
