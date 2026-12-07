//! Pay runs (WP-404, PRL-2, PRL-3, PRL-8): types and pure rules. Storage and the build, lock and retro services live in
//! `hrms_store::pay_runs`.
//!
//! A run pays one legal employer for one pay period. `draft` → `review` (built) → `locked` (period closed, time and
//! inputs consumed) → `exported` (WP-406). Retro pay is the difference between what a locked period paid and what the
//! same period recalculates to under the agreement versions in force now.
use chrono::{DateTime, Datelike, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::Result;
use crate::money::Cents;
use crate::overtime::{WeekResult, format_cents};
use crate::pay_calc::PayLineOut;
use crate::time::Minutes;
use crate::validate::Validator;
use crate::workers::WorkerType;

/// Longest note on a pay run, in characters.
pub const MAX_NOTES: usize = 1000;

/// Where a pay run is in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PayRunStatus {
    Draft,
    Review,
    Locked,
    Exported,
}

impl PayRunStatus {
    /// The stored and API spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            PayRunStatus::Draft => "draft",
            PayRunStatus::Review => "review",
            PayRunStatus::Locked => "locked",
            PayRunStatus::Exported => "exported",
        }
    }

    /// Inverse of `as_str`.
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "draft" => PayRunStatus::Draft,
            "review" => PayRunStatus::Review,
            "locked" => PayRunStatus::Locked,
            "exported" => PayRunStatus::Exported,
            _ => return None,
        })
    }
}

/// A run can be (re)built while it is a draft or in review.
pub fn can_build(status: PayRunStatus) -> bool {
    matches!(status, PayRunStatus::Draft | PayRunStatus::Review)
}

/// Only a run in review can be locked.
pub fn can_lock(status: PayRunStatus) -> bool {
    status == PayRunStatus::Review
}

/// A locked or exported run has paid its workers: their pay is visible to them.
pub fn is_locked(status: PayRunStatus) -> bool {
    matches!(status, PayRunStatus::Locked | PayRunStatus::Exported)
}

/// One pay run: one legal employer and one pay period.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PayRun {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub pay_period_id: Uuid,
    pub legal_employer_id: Uuid,
    pub status: PayRunStatus,
    /// Sum of every worker's gross for the run, including retro lines.
    pub gross_total: Cents,
    pub worker_count: i32,
    pub created_by: Uuid,
    pub locked_by: Option<Uuid>,
    pub locked_at: Option<DateTime<Utc>>,
    pub notes: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// One workweek's pay picture, as stored with a worker's run. The serializable form of `overtime::WeekResult`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WeekSummary {
    pub week_start: NaiveDate,
    pub total_minutes: Minutes,
    pub regular_minutes: Minutes,
    pub overtime_minutes: Minutes,
    pub straight_time: Cents,
    pub regular_rate_per_hour: Cents,
    pub overtime_premium: Cents,
    pub explanation: Vec<String>,
}

impl From<&WeekResult> for WeekSummary {
    fn from(w: &WeekResult) -> Self {
        WeekSummary {
            week_start: w.week_start,
            total_minutes: w.total_minutes,
            regular_minutes: w.regular_minutes,
            overtime_minutes: w.overtime_minutes,
            straight_time: w.straight_time,
            regular_rate_per_hour: w.regular_rate_per_hour,
            overtime_premium: w.overtime_premium,
            explanation: w.explanation.clone(),
        }
    }
}

impl From<&WeekSummary> for WeekResult {
    fn from(w: &WeekSummary) -> Self {
        WeekResult {
            week_start: w.week_start,
            total_minutes: w.total_minutes,
            regular_minutes: w.regular_minutes,
            overtime_minutes: w.overtime_minutes,
            straight_time: w.straight_time,
            regular_rate_per_hour: w.regular_rate_per_hour,
            overtime_premium: w.overtime_premium,
            explanation: w.explanation.clone(),
        }
    }
}

/// One worker's pay in one run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PayRunWorker {
    pub id: Uuid,
    pub pay_run_id: Uuid,
    pub worker_id: Uuid,
    pub worker_type: WorkerType,
    pub gross: Cents,
    /// Hours worked in the period, from approved time. Drives time-off accrual at lock.
    pub worked_minutes: Minutes,
    /// The compensation agreement version the lines were calculated on.
    pub agreement_id: Option<Uuid>,
    pub warnings: Vec<String>,
    pub weeks: Vec<WeekSummary>,
}

/// One pay line of a worker in a run. `for_period_id` is set on retro lines: the earlier period they pay for.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PayRunLine {
    pub id: Uuid,
    pub pay_run_id: Uuid,
    pub worker_id: Uuid,
    pub position: i32,
    pub for_period_id: Option<Uuid>,
    #[serde(flatten)]
    pub line: PayLineOut,
}

/// Body of `POST /pay-runs`. The legal employer comes from the period's pay schedule.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewPayRun {
    pub pay_period_id: Uuid,
    #[serde(default)]
    pub notes: Option<String>,
}

/// Pure: the notes are at most `MAX_NOTES` characters.
pub fn validate_new_pay_run(input: &NewPayRun) -> Result<()> {
    let mut v = Validator::new();
    v.optional("notes", input.notes.as_deref(), MAX_NOTES);
    v.finish()
}

/// Filters for `GET /pay-runs`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct PayRunFilter {
    pub pay_period_id: Option<Uuid>,
    pub status: Option<PayRunStatus>,
}

/// A worker's totals inside a run detail.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct WorkerTotal {
    pub worker_id: Uuid,
    pub worker_type: WorkerType,
    pub gross: Cents,
    pub worked_minutes: Minutes,
    pub warnings: Vec<String>,
}

/// `GET /pay-runs/{id}`: the run and every worker's totals.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PayRunDetail {
    #[serde(flatten)]
    pub run: PayRun,
    pub workers: Vec<WorkerTotal>,
}

/// `GET /pay-runs/{id}/workers/{worker_id}`. Warnings are for people with `PayRead` only.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct WorkerDetail {
    pub pay_run_id: Uuid,
    pub worker_id: Uuid,
    pub worker_type: WorkerType,
    pub gross: Cents,
    pub worked_minutes: Minutes,
    pub lines: Vec<PayRunLine>,
    pub weeks: Vec<WeekSummary>,
    pub warnings: Vec<String>,
}

/// One locked run's pay for the signed-in worker (`GET /me/pay`).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MyPayRun {
    pub pay_run_id: Uuid,
    pub pay_period_id: Uuid,
    pub start_date: NaiveDate,
    pub end_date: NaiveDate,
    pub pay_date: NaiveDate,
    pub status: PayRunStatus,
    pub gross: Cents,
    pub lines: Vec<PayRunLine>,
}

/// What a retro comparison of one earlier period comes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetroOutcome {
    /// The recalculation matches what was paid.
    Unchanged,
    /// Pay one more amount for the period.
    Add(Cents),
    /// The recalculation is lower than what was paid. Never recovered in v0.4; reported as a warning.
    Reduce(Cents),
}

/// Pure: compares a period's recalculated gross with what was already paid for it.
pub fn retro_outcome(recalculated: Cents, already_paid: Cents) -> RetroOutcome {
    let diff = recalculated.0 - already_paid.0;
    match diff.cmp(&0) {
        std::cmp::Ordering::Greater => RetroOutcome::Add(Cents(diff)),
        std::cmp::Ordering::Less => RetroOutcome::Reduce(Cents(-diff)),
        std::cmp::Ordering::Equal => RetroOutcome::Unchanged,
    }
}

/// Pure: "Nov 1–15" for a period in one month, "Oct 16–Nov 15" across months.
pub fn period_label(start: NaiveDate, end: NaiveDate) -> String {
    let month = |d: NaiveDate| d.format("%b").to_string();
    if start.year() == end.year() && start.month() == end.month() {
        format!("{} {}–{}", month(start), start.day(), end.day())
    } else {
        format!(
            "{} {}–{} {}",
            month(start),
            start.day(),
            month(end),
            end.day()
        )
    }
}

/// Pure: the retro line's explanation. `effective` is the agreement version's effective date when the period was
/// recalculated under a new version; `None` for a correction to the period's time or inputs.
pub fn retro_explanation(
    effective: Option<NaiveDate>,
    period: (NaiveDate, NaiveDate),
    amount: Cents,
) -> String {
    let label = period_label(period.0, period.1);
    match effective {
        Some(d) => format!(
            "Rate change effective {}: +{} for period {}",
            d.format("%Y-%m-%d"),
            format_cents(amount),
            label
        ),
        None => format!("Correction for period {}: +{}", label, format_cents(amount)),
    }
}

/// Pure: the warning for a period that now recalculates lower than it paid.
pub fn retro_reduction_warning(period: (NaiveDate, NaiveDate), amount: Cents) -> String {
    format!(
        "period {} recalculates {} lower than was paid; not recovered in v0.4",
        period_label(period.0, period.1),
        format_cents(amount)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pay_calc::EarningType;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    #[test]
    fn status_strings_round_trip_and_gates() {
        for s in [
            PayRunStatus::Draft,
            PayRunStatus::Review,
            PayRunStatus::Locked,
            PayRunStatus::Exported,
        ] {
            assert_eq!(PayRunStatus::parse(s.as_str()), Some(s));
        }
        assert_eq!(PayRunStatus::parse("voided"), None);

        assert!(can_build(PayRunStatus::Draft));
        assert!(can_build(PayRunStatus::Review));
        assert!(!can_build(PayRunStatus::Locked));
        assert!(!can_build(PayRunStatus::Exported));

        assert!(can_lock(PayRunStatus::Review));
        assert!(!can_lock(PayRunStatus::Draft));
        assert!(!can_lock(PayRunStatus::Locked));

        assert!(!is_locked(PayRunStatus::Review));
        assert!(is_locked(PayRunStatus::Locked));
        assert!(is_locked(PayRunStatus::Exported));
    }

    #[test]
    fn retro_outcome_table() {
        let cases = [
            (10_000, 10_000, RetroOutcome::Unchanged),
            (12_000, 10_000, RetroOutcome::Add(Cents(2_000))),
            (9_000, 10_000, RetroOutcome::Reduce(Cents(1_000))),
            (0, 0, RetroOutcome::Unchanged),
        ];
        for (recalc, paid, want) in cases {
            assert_eq!(
                retro_outcome(Cents(recalc), Cents(paid)),
                want,
                "{recalc} vs {paid}"
            );
        }
    }

    #[test]
    fn period_labels() {
        assert_eq!(period_label(d(2026, 11, 1), d(2026, 11, 15)), "Nov 1–15");
        assert_eq!(
            period_label(d(2026, 10, 16), d(2026, 11, 15)),
            "Oct 16–Nov 15"
        );
    }

    #[test]
    fn retro_explanations_match_the_spec_wording() {
        assert_eq!(
            retro_explanation(
                Some(d(2026, 11, 1)),
                (d(2026, 11, 1), d(2026, 11, 15)),
                Cents(4_000)
            ),
            "Rate change effective 2026-11-01: +$40.00 for period Nov 1–15"
        );
        assert_eq!(
            retro_explanation(None, (d(2026, 11, 1), d(2026, 11, 15)), Cents(125)),
            "Correction for period Nov 1–15: +$1.25"
        );
        assert!(
            retro_reduction_warning((d(2026, 11, 1), d(2026, 11, 15)), Cents(1_000))
                .contains("$10.00 lower")
        );
    }

    #[test]
    fn notes_are_limited() {
        let ok = NewPayRun {
            pay_period_id: crate::ids::new_id(),
            notes: Some("fine".into()),
        };
        assert!(validate_new_pay_run(&ok).is_ok());
        let long = NewPayRun {
            notes: Some("x".repeat(MAX_NOTES + 1)),
            ..ok
        };
        assert!(validate_new_pay_run(&long).is_err());
    }

    #[test]
    fn week_summary_round_trips_through_week_result() {
        let w = WeekResult {
            week_start: d(2026, 3, 1),
            total_minutes: Minutes(2400),
            regular_minutes: Minutes(2400),
            overtime_minutes: Minutes(0),
            straight_time: Cents(60_000),
            regular_rate_per_hour: Cents(2500),
            overtime_premium: Cents(0),
            explanation: vec!["40h".into()],
        };
        let s = WeekSummary::from(&w);
        let json = serde_json::to_string(&s).unwrap();
        let back: WeekSummary = serde_json::from_str(&json).unwrap();
        assert_eq!(WeekResult::from(&back), w);
    }

    #[test]
    fn earning_strings_are_snake_case() {
        let v = serde_json::to_value(EarningType::Retro).unwrap();
        assert_eq!(v, serde_json::json!("retro"));
    }
}
