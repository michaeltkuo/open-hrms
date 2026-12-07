//! WP-201: jurisdiction rules tables (federal, FL, GA). Pure data and pure functions; no I/O.
//!
//! The tables live in `crates/core/rules/*.json`. They are embedded with `include_str!` and
//! parsed once. State lookups accept any letter case. Unknown states fall back to federal.
use std::sync::LazyLock;

use chrono::{Datelike, Days, NaiveDate};
use serde::{Deserialize, Serialize};

use crate::money::Cents;
use crate::workers::WorkerType;

/// The minimum wage in force for a state on a date (the higher of federal and state).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MinimumWage {
    pub cents: Cents,
    pub tipped_cents: Cents,
    pub source: String,
    pub effective: NaiveDate,
}

/// One minimum wage rate and the date it took effect.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WageRate {
    pub effective: NaiveDate,
    pub cents: Cents,
    /// Tipped cash wage. Absent when the state sets no tipped rate of its own.
    #[serde(default)]
    pub tipped_cents: Option<Cents>,
    pub source: String,
}

/// Federal overtime threshold.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Overtime {
    pub weekly_hours: u32,
    pub daily_hours: Option<u32>,
    pub source: String,
}

/// E-Verify size trigger.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EVerify {
    /// Employers with at least this many employees must use E-Verify.
    pub min_employees: u32,
    pub source: String,
}

/// Notice the employer must give at separation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SeparationNotice {
    pub form: String,
    pub source: String,
}

/// Record retention periods in years.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RetentionYears {
    pub payroll: u32,
    pub time_cards: u32,
    pub i9_after_hire: u32,
    pub i9_after_end: u32,
    pub personnel_file: u32,
}

/// One jurisdiction's rules, as stored in `crates/core/rules/<name>.json`.
/// Keys a jurisdiction does not use are omitted. Federal rules apply where a state has none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Jurisdiction {
    /// "US" for federal, otherwise the two-letter state code.
    pub code: String,
    #[serde(default)]
    pub minimum_wage: Vec<WageRate>,
    pub overtime: Option<Overtime>,
    pub new_hire_report_days: Option<u32>,
    pub everify: Option<EVerify>,
    pub withholding_form: Option<String>,
    pub separation_notice: Option<SeparationNotice>,
    pub retention_years: Option<RetentionYears>,
    /// Form 1099-NEC reporting threshold by tax year (federal only). Empty when the table has none.
    #[serde(default)]
    pub nec_1099_threshold: Vec<Nec1099Threshold>,
    /// Values that still need checking against the agency before release.
    #[serde(default)]
    pub verify: Vec<String>,
}

/// The 1099-NEC reporting threshold from a tax year on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Nec1099Threshold {
    pub tax_year: i32,
    pub cents: Cents,
    pub source: String,
}

static FEDERAL: LazyLock<Jurisdiction> =
    LazyLock::new(|| load("federal", include_str!("../rules/federal.json")));
static FL: LazyLock<Jurisdiction> = LazyLock::new(|| load("fl", include_str!("../rules/fl.json")));
static GA: LazyLock<Jurisdiction> = LazyLock::new(|| load("ga", include_str!("../rules/ga.json")));

fn load(name: &str, json: &str) -> Jurisdiction {
    serde_json::from_str(json).unwrap_or_else(|e| panic!("rules/{name}.json is invalid: {e}"))
}

/// Every parsed jurisdiction: federal first, then the states in v1 scope.
pub fn jurisdictions() -> [&'static Jurisdiction; 3] {
    [&FEDERAL, &FL, &GA]
}

/// The state table for a code, or `None` for states without a table (federal rules apply).
fn state_table(state: &str) -> Option<&'static Jurisdiction> {
    if state.eq_ignore_ascii_case("FL") {
        Some(&FL)
    } else if state.eq_ignore_ascii_case("GA") {
        Some(&GA)
    } else {
        None
    }
}

/// The rate in force on `on`: the latest entry that has taken effect. If `on` predates every
/// entry, the earliest one is used.
fn rate_in_force(rates: &[WageRate], on: NaiveDate) -> Option<&WageRate> {
    rates
        .iter()
        .filter(|r| r.effective <= on)
        .max_by_key(|r| r.effective)
        .or_else(|| rates.iter().min_by_key(|r| r.effective))
}

fn federal_wage(on: NaiveDate) -> MinimumWage {
    let r = rate_in_force(&FEDERAL.minimum_wage, on);
    MinimumWage {
        cents: r.map(|r| r.cents).unwrap_or_default(),
        tipped_cents: r.and_then(|r| r.tipped_cents).unwrap_or_default(),
        source: r.map(|r| r.source.clone()).unwrap_or_default(),
        effective: r.map_or(on, |r| r.effective),
    }
}

/// The higher of federal and the state rate in force on `on`. Unknown state → federal.
/// A state with no tipped rate of its own uses the federal tipped rate.
/// Ties go to federal.
pub fn minimum_wage(state: &str, on: NaiveDate) -> MinimumWage {
    let federal = federal_wage(on);
    match state_table(state).and_then(|j| rate_in_force(&j.minimum_wage, on)) {
        Some(s) if s.cents > federal.cents => MinimumWage {
            cents: s.cents,
            tipped_cents: s.tipped_cents.unwrap_or(federal.tipped_cents),
            source: s.source.clone(),
            effective: s.effective,
        },
        _ => federal,
    }
}

/// Weekly overtime threshold in hours. Federal (40) applies where a state has no rule.
pub fn overtime_weekly_hours(state: &str) -> u32 {
    state_table(state)
        .and_then(|j| j.overtime.as_ref())
        .or(FEDERAL.overtime.as_ref())
        .map_or(40, |o| o.weekly_hours)
}

/// The date a new-hire report is due: the hire date plus the state's day count.
/// `None` when the state has no new-hire reporting rule (including federal).
pub fn new_hire_report_due(state: &str, hire_date: NaiveDate) -> Option<NaiveDate> {
    let days = state_table(state)?.new_hire_report_days?;
    hire_date.checked_add_days(Days::new(u64::from(days)))
}

/// True when the employer's size meets the state's E-Verify threshold.
pub fn everify_required(state: &str, employee_count: u32) -> bool {
    state_table(state)
        .and_then(|j| j.everify.as_ref())
        .is_some_and(|e| employee_count >= e.min_employees)
}

/// The state withholding form (for example "G-4" in Georgia). `None` when the state has none.
/// The federal W-4 is not returned here.
pub fn withholding_form(state: &str) -> Option<&'static str> {
    state_table(state)?.withholding_form.as_deref()
}

/// I-9 Section 2: the third business day (Mon–Fri) after the first day of work.
/// Holidays are ignored in v0.2.
pub fn i9_section2_due(first_day: NaiveDate) -> NaiveDate {
    add_business_days(first_day, 3)
}

/// The Form 1099-NEC reporting threshold for a tax year: the entry with the latest `tax_year` at or before
/// `tax_year`. Years before the table use its earliest entry; years after it use the latest known value
/// (the table says the threshold is indexed after 2026, so later years need a new entry).
pub fn nec_1099_threshold(tax_year: i32) -> Cents {
    let table = &FEDERAL.nec_1099_threshold;
    table
        .iter()
        .filter(|t| t.tax_year <= tax_year)
        .max_by_key(|t| t.tax_year)
        .or_else(|| table.iter().min_by_key(|t| t.tax_year))
        .map_or(Cents(60000), |t| t.cents)
}

/// Adds `n` business days (Mon–Fri) to `d`. Weekends are skipped; holidays are not.
pub fn add_business_days(d: NaiveDate, n: u32) -> NaiveDate {
    let mut day = d;
    let mut left = n;
    while left > 0 {
        let Some(next) = day.checked_add_days(Days::new(1)) else {
            break;
        };
        day = next;
        if next.weekday().number_from_monday() <= 5 {
            left -= 1;
        }
    }
    day
}

/// A task a worker or employer must finish during onboarding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Requirement {
    /// Stable identifier (WP-211 relies on it).
    pub key: &'static str,
    pub title: &'static str,
    pub kind: RequirementKind,
    pub assignee: Assignee,
    /// The form to fill in, when `kind` is `Form`.
    pub form_key: Option<&'static str>,
    pub due: DueRule,
    pub required: bool,
    /// Where the rule comes from (a statute, form or document reference).
    pub source: &'static str,
}

/// What kind of task a requirement is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequirementKind {
    Form,
    Upload,
    Employer,
}

/// Who completes a requirement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Assignee {
    Worker,
    Employer,
}

/// When a requirement is due, relative to the start date.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DueRule {
    /// The day before the start date.
    BeforeStart,
    OnStart,
    BusinessDaysAfterStart(u32),
    DaysAfterStart(u32),
    /// No due date.
    None,
}

const PRD_ONB: &str = "PRD ONB-6";
const HR_COVERAGE: &str = "HR-COVERAGE §4";

const fn worker_form(
    key: &'static str,
    title: &'static str,
    due: DueRule,
    source: &'static str,
) -> Requirement {
    Requirement {
        key,
        title,
        kind: RequirementKind::Form,
        assignee: Assignee::Worker,
        form_key: Some(key),
        due,
        required: true,
        source,
    }
}

const fn employer_task(
    key: &'static str,
    title: &'static str,
    due: DueRule,
    source: &'static str,
) -> Requirement {
    Requirement {
        key,
        title,
        kind: RequirementKind::Employer,
        assignee: Assignee::Employer,
        form_key: None,
        due,
        required: true,
        source,
    }
}

const fn optional(mut r: Requirement) -> Requirement {
    r.required = false;
    r
}

/// Onboarding requirements for a worker type in a state, given the employer's employee count.
pub fn onboarding_requirements(
    worker_type: WorkerType,
    state: &str,
    employee_count: u32,
) -> Vec<Requirement> {
    match worker_type {
        WorkerType::Employee => employee_requirements(state, employee_count),
        WorkerType::Contractor => contractor_requirements(),
    }
}

fn employee_requirements(state: &str, employee_count: u32) -> Vec<Requirement> {
    let mut v = vec![
        worker_form(
            "personal_info",
            "Personal information",
            DueRule::BeforeStart,
            PRD_ONB,
        ),
        worker_form(
            "emergency_contact",
            "Emergency contact",
            DueRule::OnStart,
            PRD_ONB,
        ),
        worker_form(
            "w4",
            "Federal tax withholding (W-4)",
            DueRule::OnStart,
            "IRS Form W-4",
        ),
        worker_form(
            "i9_section1",
            "Form I-9, Section 1",
            DueRule::OnStart,
            "8 CFR 274a.2",
        ),
        employer_task(
            "i9_section2",
            "Form I-9, Section 2 (employer)",
            DueRule::BusinessDaysAfterStart(3),
            "8 CFR 274a.2",
        ),
        optional(worker_form(
            "direct_deposit",
            "Direct deposit authorization",
            DueRule::OnStart,
            PRD_ONB,
        )),
    ];
    if let Some(days) = state_table(state).and_then(|j| j.new_hire_report_days) {
        v.push(employer_task(
            "new_hire_report",
            "State new-hire report",
            DueRule::DaysAfterStart(days),
            HR_COVERAGE,
        ));
    }
    if withholding_form(state) == Some("G-4") {
        v.push(worker_form(
            "g4",
            "Georgia withholding (G-4)",
            DueRule::OnStart,
            HR_COVERAGE,
        ));
    }
    if everify_required(state, employee_count) {
        v.push(employer_task(
            "everify",
            "E-Verify case",
            DueRule::BusinessDaysAfterStart(3),
            HR_COVERAGE,
        ));
    }
    v
}

fn contractor_requirements() -> Vec<Requirement> {
    vec![
        worker_form(
            "personal_info",
            "Personal information",
            DueRule::BeforeStart,
            PRD_ONB,
        ),
        worker_form(
            "w9",
            "Taxpayer identification (W-9)",
            DueRule::BeforeStart,
            "IRS Form W-9",
        ),
        optional(worker_form(
            "direct_deposit",
            "Direct deposit authorization",
            DueRule::OnStart,
            PRD_ONB,
        )),
        optional(Requirement {
            key: "certificate_of_insurance",
            title: "Certificate of insurance",
            kind: RequirementKind::Upload,
            assignee: Assignee::Worker,
            form_key: None,
            due: DueRule::None,
            required: false,
            source: PRD_ONB,
        }),
    ]
}

/// The calendar date a rule falls due for a start date. `None` for `DueRule::None`.
pub fn due_date(rule: DueRule, start: NaiveDate) -> Option<NaiveDate> {
    match rule {
        DueRule::BeforeStart => start.checked_sub_days(Days::new(1)),
        DueRule::OnStart => Some(start),
        DueRule::BusinessDaysAfterStart(n) => Some(add_business_days(start, n)),
        DueRule::DaysAfterStart(n) => start.checked_add_days(Days::new(u64::from(n))),
        DueRule::None => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).expect("valid test date")
    }

    fn keys(reqs: &[Requirement]) -> Vec<&'static str> {
        reqs.iter().map(|r| r.key).collect()
    }

    #[test]
    fn tables_parse_with_expected_codes() {
        let codes: Vec<&str> = jurisdictions().iter().map(|j| j.code.as_str()).collect();
        assert_eq!(codes, ["US", "FL", "GA"]);
    }

    #[test]
    fn every_wage_entry_has_a_source() {
        for j in jurisdictions() {
            for r in &j.minimum_wage {
                assert!(!r.source.is_empty(), "{} wage entry without source", j.code);
            }
        }
    }

    #[test]
    fn federal_table_is_nonempty() {
        assert!(!FEDERAL.minimum_wage.is_empty());
    }

    #[test]
    fn minimum_wage_florida_steps_on_sept_30() {
        assert_eq!(minimum_wage("FL", d(2026, 9, 29)).cents, Cents(1400));
        assert_eq!(minimum_wage("FL", d(2026, 9, 30)).cents, Cents(1500));
        assert_eq!(minimum_wage("FL", d(2025, 9, 30)).cents, Cents(1400));
        assert_eq!(minimum_wage("FL", d(2024, 9, 30)).cents, Cents(1300));
    }

    #[test]
    fn minimum_wage_tipped_florida() {
        assert_eq!(minimum_wage("FL", d(2026, 10, 1)).tipped_cents, Cents(1198));
        assert_eq!(minimum_wage("FL", d(2026, 9, 29)).tipped_cents, Cents(1098));
    }

    #[test]
    fn minimum_wage_georgia_is_federal() {
        let w = minimum_wage("GA", d(2026, 10, 1));
        assert_eq!(w.cents, Cents(725));
        assert_eq!(w.tipped_cents, Cents(213));
        assert_eq!(w.source, "29 U.S.C. 206; DOL");
        assert_eq!(w.effective, d(2009, 7, 24));
    }

    #[test]
    fn minimum_wage_unknown_state_is_federal_and_case_insensitive() {
        assert_eq!(minimum_wage("TX", d(2026, 1, 1)).cents, Cents(725));
        assert_eq!(minimum_wage("fl", d(2026, 10, 1)).cents, Cents(1500));
    }

    #[test]
    fn minimum_wage_before_first_entry_uses_earliest() {
        assert_eq!(minimum_wage("US", d(1990, 1, 1)).cents, Cents(725));
    }

    #[test]
    fn overtime_is_40_for_all_v1_jurisdictions() {
        for s in ["US", "FL", "GA", "TX"] {
            assert_eq!(overtime_weekly_hours(s), 40, "{s}");
        }
    }

    #[test]
    fn new_hire_report_florida_and_georgia() {
        assert_eq!(
            new_hire_report_due("FL", d(2026, 3, 1)),
            Some(d(2026, 3, 21))
        );
        assert_eq!(
            new_hire_report_due("GA", d(2026, 3, 1)),
            Some(d(2026, 3, 11))
        );
        assert_eq!(new_hire_report_due("US", d(2026, 3, 1)), None);
        assert_eq!(new_hire_report_due("TX", d(2026, 3, 1)), None);
    }

    #[test]
    fn everify_georgia_thresholds() {
        assert!(!everify_required("GA", 10));
        assert!(everify_required("GA", 11));
    }

    #[test]
    fn everify_florida_thresholds() {
        assert!(!everify_required("FL", 24));
        assert!(everify_required("FL", 25));
    }

    #[test]
    fn everify_federal_and_unknown_never_required() {
        assert!(!everify_required("US", 500));
        assert!(!everify_required("TX", 500));
    }

    #[test]
    fn withholding_forms() {
        assert_eq!(withholding_form("GA"), Some("G-4"));
        assert_eq!(withholding_form("FL"), None);
        assert_eq!(withholding_form("US"), None);
    }

    #[test]
    fn i9_section2_for_every_weekday_start() {
        // Mon → Thu, Tue → Fri, Wed → Mon, Thu → Tue, Fri → Wed (2026-12-07 is a Monday).
        assert_eq!(i9_section2_due(d(2026, 12, 7)), d(2026, 12, 10));
        assert_eq!(i9_section2_due(d(2026, 12, 8)), d(2026, 12, 11));
        assert_eq!(i9_section2_due(d(2026, 12, 9)), d(2026, 12, 14));
        assert_eq!(i9_section2_due(d(2026, 12, 10)), d(2026, 12, 15));
        assert_eq!(i9_section2_due(d(2026, 12, 11)), d(2026, 12, 16));
    }

    #[test]
    fn business_days_skip_weekends() {
        assert_eq!(add_business_days(d(2026, 12, 11), 1), d(2026, 12, 14));
        assert_eq!(add_business_days(d(2026, 12, 11), 0), d(2026, 12, 11));
    }

    fn keys_for(t: WorkerType, state: &str, count: u32) -> Vec<&'static str> {
        keys(&onboarding_requirements(t, state, count))
    }

    #[test]
    fn employee_requirement_keys_by_state() {
        assert_eq!(
            keys_for(WorkerType::Employee, "GA", 12),
            [
                "personal_info",
                "emergency_contact",
                "w4",
                "i9_section1",
                "i9_section2",
                "direct_deposit",
                "new_hire_report",
                "g4",
                "everify",
            ]
        );
        assert_eq!(
            keys_for(WorkerType::Employee, "FL", 24),
            [
                "personal_info",
                "emergency_contact",
                "w4",
                "i9_section1",
                "i9_section2",
                "direct_deposit",
                "new_hire_report",
            ]
        );
        assert_eq!(
            keys_for(WorkerType::Employee, "TX", 500),
            [
                "personal_info",
                "emergency_contact",
                "w4",
                "i9_section1",
                "i9_section2",
                "direct_deposit",
            ]
        );
    }

    #[test]
    fn contractor_requirement_keys() {
        assert_eq!(
            keys_for(WorkerType::Contractor, "GA", 500),
            [
                "personal_info",
                "w9",
                "direct_deposit",
                "certificate_of_insurance"
            ]
        );
    }

    #[test]
    fn optional_requirements_are_marked() {
        let reqs = onboarding_requirements(WorkerType::Contractor, "FL", 1);
        let optional: Vec<&str> = reqs.iter().filter(|r| !r.required).map(|r| r.key).collect();
        assert_eq!(optional, ["direct_deposit", "certificate_of_insurance"]);
    }

    #[test]
    fn employee_due_rules() {
        let reqs = onboarding_requirements(WorkerType::Employee, "GA", 12);
        let find = |k: &str| {
            reqs.iter()
                .find(|r| r.key == k)
                .expect("requirement exists")
        };
        assert_eq!(find("personal_info").due, DueRule::BeforeStart);
        assert_eq!(find("w4").due, DueRule::OnStart);
        assert_eq!(find("i9_section2").due, DueRule::BusinessDaysAfterStart(3));
        assert_eq!(find("new_hire_report").due, DueRule::DaysAfterStart(10));
        assert_eq!(find("everify").due, DueRule::BusinessDaysAfterStart(3));
        assert_eq!(find("i9_section2").assignee, Assignee::Employer);
        assert_eq!(find("w4").form_key, Some("w4"));
        assert_eq!(find("i9_section2").form_key, None);
    }

    #[test]
    fn due_dates() {
        let start = d(2026, 12, 7); // Monday
        assert_eq!(due_date(DueRule::BeforeStart, start), Some(d(2026, 12, 6)));
        assert_eq!(due_date(DueRule::OnStart, start), Some(start));
        assert_eq!(
            due_date(DueRule::BusinessDaysAfterStart(3), start),
            Some(d(2026, 12, 10))
        );
        assert_eq!(
            due_date(DueRule::DaysAfterStart(20), start),
            Some(d(2026, 12, 27))
        );
        assert_eq!(due_date(DueRule::None, start), None);
    }

    #[test]
    fn minimum_wage_source_and_effective_for_florida() {
        let w = minimum_wage("FL", d(2026, 10, 1));
        assert_eq!(w.effective, d(2026, 9, 30));
        assert!(w.source.contains("art. X §24"));
    }

    #[test]
    fn verify_lists_are_populated_for_states() {
        assert!(!FL.verify.is_empty());
        assert!(!GA.verify.is_empty());
        assert!(!FEDERAL.verify.is_empty());
    }
}
