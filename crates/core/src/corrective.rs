//! Corrective actions and performance improvement plans (WP-502; FBK-6).
//!
//! Pure rules and entity shapes only. Storage, visibility and permissions live in
//! `hrms_store::corrective`. Follows the reference slice in `organization.rs`:
//! entity struct → `New*` input → `Update*` input → `validate_*` fns → tests.
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::Result;
use crate::serde_util::{double_option, trimmed_opt};
use crate::validate::Validator;

/// Longest summary, in characters.
pub const SUMMARY_MAX: usize = 500;
/// Longest details text, in characters.
pub const DETAILS_MAX: usize = 20_000;
/// Longest expectations, consequences or worker comment, in characters.
pub const TEXT_MAX: usize = 5_000;
/// Longest allowed performance improvement plan, in days from start to end.
pub const PIP_MAX_DAYS: i64 = 180;
/// Shown in the acknowledge response: receipt is not agreement.
pub const ACKNOWLEDGE_NOTE: &str =
    "Acknowledging confirms that you received this notice. It does not mean you agree with it.";

/// How serious the corrective step is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CorrectiveLevel {
    VerbalWarning,
    WrittenWarning,
    FinalWarning,
    /// A performance improvement plan with a start and end date.
    Pip,
}

impl CorrectiveLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            CorrectiveLevel::VerbalWarning => "verbal_warning",
            CorrectiveLevel::WrittenWarning => "written_warning",
            CorrectiveLevel::FinalWarning => "final_warning",
            CorrectiveLevel::Pip => "pip",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "verbal_warning" => CorrectiveLevel::VerbalWarning,
            "written_warning" => CorrectiveLevel::WrittenWarning,
            "final_warning" => CorrectiveLevel::FinalWarning,
            "pip" => CorrectiveLevel::Pip,
            _ => return None,
        })
    }
}

/// Lifecycle: `Draft` (editable, hidden from the worker) → `Issued` → `Acknowledged` → `Closed`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CorrectiveStatus {
    Draft,
    Issued,
    Acknowledged,
    Closed,
}

impl CorrectiveStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            CorrectiveStatus::Draft => "draft",
            CorrectiveStatus::Issued => "issued",
            CorrectiveStatus::Acknowledged => "acknowledged",
            CorrectiveStatus::Closed => "closed",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "draft" => CorrectiveStatus::Draft,
            "issued" => CorrectiveStatus::Issued,
            "acknowledged" => CorrectiveStatus::Acknowledged,
            "closed" => CorrectiveStatus::Closed,
            _ => return None,
        })
    }
}

/// Result of a performance improvement plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PipOutcome {
    Successful,
    Extended,
    Unsuccessful,
}

impl PipOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            PipOutcome::Successful => "successful",
            PipOutcome::Extended => "extended",
            PipOutcome::Unsuccessful => "unsuccessful",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "successful" => PipOutcome::Successful,
            "extended" => PipOutcome::Extended,
            "unsuccessful" => PipOutcome::Unsuccessful,
            _ => return None,
        })
    }
}

/// A corrective action issued to one employee.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CorrectiveAction {
    pub id: Uuid,
    pub organization_id: Uuid,
    /// Always an employee (contractors are refused).
    pub worker_id: Uuid,
    pub level: CorrectiveLevel,
    pub incident_date: NaiveDate,
    pub summary: String,
    pub details: String,
    pub expectations: String,
    pub consequences: String,
    /// Set only for a `Pip`.
    pub pip_start: Option<NaiveDate>,
    /// Set only for a `Pip`.
    pub pip_end: Option<NaiveDate>,
    pub status: CorrectiveStatus,
    pub issued_at: Option<DateTime<Utc>>,
    pub issued_by: Option<Uuid>,
    pub acknowledged_at: Option<DateTime<Utc>>,
    /// The signature recorded when the worker acknowledged.
    pub signature_id: Option<Uuid>,
    pub worker_comment: Option<String>,
    /// Required when a PIP is closed; not used otherwise.
    pub outcome: Option<PipOutcome>,
    pub closed_at: Option<DateTime<Utc>>,
    pub created_by: Uuid,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Input for creating a draft corrective action.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewCorrectiveAction {
    pub level: CorrectiveLevel,
    pub incident_date: NaiveDate,
    pub summary: String,
    #[serde(default)]
    pub details: String,
    pub expectations: String,
    pub consequences: String,
    #[serde(default)]
    pub pip_start: Option<NaiveDate>,
    #[serde(default)]
    pub pip_end: Option<NaiveDate>,
}

/// Changes to a draft. Absent fields stay as they are. For the PIP dates, `null` clears the date.
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct UpdateCorrectiveAction {
    pub level: Option<CorrectiveLevel>,
    pub incident_date: Option<NaiveDate>,
    pub summary: Option<String>,
    pub details: Option<String>,
    pub expectations: Option<String>,
    pub consequences: Option<String>,
    #[serde(default, deserialize_with = "double_option")]
    pub pip_start: Option<Option<NaiveDate>>,
    #[serde(default, deserialize_with = "double_option")]
    pub pip_end: Option<Option<NaiveDate>>,
}

/// The worker's acknowledgement: a typed name, the consent tick and an optional comment.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AcknowledgeCorrectiveAction {
    pub typed_name: String,
    pub consent: bool,
    #[serde(default, deserialize_with = "trimmed_opt")]
    pub comment: Option<String>,
}

/// Input for closing an action. `outcome` is required for a PIP and refused otherwise.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CloseCorrectiveAction {
    #[serde(default)]
    pub outcome: Option<PipOutcome>,
}

/// The acknowledge response: the action plus the receipt-not-agreement note.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AcknowledgedCorrectiveAction {
    #[serde(flatten)]
    pub action: CorrectiveAction,
    pub note: &'static str,
}

/// Checks a new draft (also used for an update after merging it with the stored draft).
pub fn validate_new_corrective_action(input: &NewCorrectiveAction) -> Result<()> {
    let mut v = Validator::new();
    v.required("summary", &input.summary, SUMMARY_MAX);
    v.optional("details", Some(&input.details), DETAILS_MAX);
    v.required("expectations", &input.expectations, TEXT_MAX);
    v.required("consequences", &input.consequences, TEXT_MAX);
    v.date("incident_date", input.incident_date);
    check_plan_dates(&mut v, input.level, input.pip_start, input.pip_end);
    v.finish()
}

/// A PIP needs both dates, the start before the end, at most `PIP_MAX_DAYS` apart. Other levels
/// must not carry PIP dates.
fn check_plan_dates(
    v: &mut Validator,
    level: CorrectiveLevel,
    start: Option<NaiveDate>,
    end: Option<NaiveDate>,
) {
    if level == CorrectiveLevel::Pip {
        match (start, end) {
            (Some(s), Some(e)) => {
                v.check(s < e, "pip_end", "must be after pip_start");
                v.check(
                    (e - s).num_days() <= PIP_MAX_DAYS,
                    "pip_end",
                    &format!("must be at most {PIP_MAX_DAYS} days after pip_start"),
                );
            }
            _ => {
                v.check(start.is_some(), "pip_start", "is required for a PIP");
                v.check(end.is_some(), "pip_end", "is required for a PIP");
            }
        }
    } else {
        v.check(start.is_none(), "pip_start", "only applies to a PIP");
        v.check(end.is_none(), "pip_end", "only applies to a PIP");
    }
}

/// Checks the optional worker comment.
pub fn validate_acknowledge(input: &AcknowledgeCorrectiveAction) -> Result<()> {
    let mut v = Validator::new();
    v.optional("comment", input.comment.as_deref(), TEXT_MAX);
    v.finish()
}

/// A PIP must close with an outcome; other levels must not have one.
pub fn validate_close(level: CorrectiveLevel, outcome: Option<PipOutcome>) -> Result<()> {
    let mut v = Validator::new();
    if level == CorrectiveLevel::Pip {
        v.check(outcome.is_some(), "outcome", "is required for a PIP");
    } else {
        v.check(outcome.is_none(), "outcome", "only applies to a PIP");
    }
    v.finish()
}

/// The text the worker acknowledges, which is hashed into the signature record.
pub fn signed_document_text(a: &CorrectiveAction) -> String {
    format!(
        "Summary:\n{}\n\nDetails:\n{}\n\nExpectations:\n{}\n\nConsequences:\n{}\n",
        a.summary, a.details, a.expectations, a.consequences
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Error;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    fn draft(level: CorrectiveLevel) -> NewCorrectiveAction {
        NewCorrectiveAction {
            level,
            incident_date: d(2026, 3, 2),
            summary: "Late to shift three times".into(),
            details: String::new(),
            expectations: "Arrive by 9:00".into(),
            consequences: "Further action".into(),
            pip_start: None,
            pip_end: None,
        }
    }

    fn fields(r: Result<()>) -> Vec<String> {
        match r {
            Err(Error::Validation(v)) => v.into_iter().map(|f| f.field).collect(),
            Err(e) => panic!("unexpected error {e:?}"),
            Ok(()) => vec![],
        }
    }

    #[test]
    fn levels_and_statuses_round_trip() {
        for l in [
            CorrectiveLevel::VerbalWarning,
            CorrectiveLevel::WrittenWarning,
            CorrectiveLevel::FinalWarning,
            CorrectiveLevel::Pip,
        ] {
            assert_eq!(CorrectiveLevel::parse(l.as_str()), Some(l));
        }
        for s in [
            CorrectiveStatus::Draft,
            CorrectiveStatus::Issued,
            CorrectiveStatus::Acknowledged,
            CorrectiveStatus::Closed,
        ] {
            assert_eq!(CorrectiveStatus::parse(s.as_str()), Some(s));
        }
        for o in [
            PipOutcome::Successful,
            PipOutcome::Extended,
            PipOutcome::Unsuccessful,
        ] {
            assert_eq!(PipOutcome::parse(o.as_str()), Some(o));
        }
        assert_eq!(CorrectiveLevel::parse("Pip"), None);
    }

    #[test]
    fn warnings_must_not_carry_pip_dates() {
        let mut input = draft(CorrectiveLevel::WrittenWarning);
        input.pip_start = Some(d(2026, 3, 1));
        input.pip_end = Some(d(2026, 4, 1));
        assert_eq!(
            fields(validate_new_corrective_action(&input)),
            ["pip_start", "pip_end"]
        );
        assert!(validate_new_corrective_action(&draft(CorrectiveLevel::FinalWarning)).is_ok());
    }

    #[test]
    fn pip_dates_are_table_checked() {
        let cases: &[(Option<NaiveDate>, Option<NaiveDate>, &[&str])] = &[
            (None, None, &["pip_start", "pip_end"]),
            (Some(d(2026, 3, 1)), None, &["pip_end"]),
            (None, Some(d(2026, 3, 1)), &["pip_start"]),
            (Some(d(2026, 4, 1)), Some(d(2026, 4, 1)), &["pip_end"]),
            (Some(d(2026, 4, 1)), Some(d(2026, 3, 1)), &["pip_end"]),
            (Some(d(2026, 1, 1)), Some(d(2026, 7, 1)), &["pip_end"]),
            (Some(d(2026, 1, 1)), Some(d(2026, 6, 30)), &[]),
        ];
        for (start, end, want) in cases {
            let mut input = draft(CorrectiveLevel::Pip);
            input.pip_start = *start;
            input.pip_end = *end;
            assert_eq!(
                fields(validate_new_corrective_action(&input)),
                *want,
                "start {start:?} end {end:?}"
            );
        }
    }

    #[test]
    fn text_limits_and_required_fields() {
        let mut input = draft(CorrectiveLevel::VerbalWarning);
        input.summary = "   ".into();
        assert_eq!(fields(validate_new_corrective_action(&input)), ["summary"]);

        let mut input = draft(CorrectiveLevel::VerbalWarning);
        input.summary = "x".repeat(SUMMARY_MAX + 1);
        input.details = "y".repeat(DETAILS_MAX + 1);
        input.expectations = String::new();
        assert_eq!(
            fields(validate_new_corrective_action(&input)),
            ["summary", "details", "expectations"]
        );
    }

    #[test]
    fn acknowledge_comment_is_bounded() {
        let ok = AcknowledgeCorrectiveAction {
            typed_name: "Ada".into(),
            consent: true,
            comment: Some("I want to add context.".into()),
        };
        assert!(validate_acknowledge(&ok).is_ok());
        let long = AcknowledgeCorrectiveAction {
            comment: Some("z".repeat(TEXT_MAX + 1)),
            ..ok
        };
        assert_eq!(fields(validate_acknowledge(&long)), ["comment"]);
    }

    #[test]
    fn close_outcome_depends_on_level() {
        assert_eq!(
            fields(validate_close(CorrectiveLevel::Pip, None)),
            ["outcome"]
        );
        assert!(validate_close(CorrectiveLevel::Pip, Some(PipOutcome::Extended)).is_ok());
        assert_eq!(
            fields(validate_close(
                CorrectiveLevel::WrittenWarning,
                Some(PipOutcome::Successful)
            )),
            ["outcome"]
        );
        assert!(validate_close(CorrectiveLevel::WrittenWarning, None).is_ok());
    }

    #[test]
    fn update_input_distinguishes_absent_from_null() {
        let u: UpdateCorrectiveAction = serde_json::from_str(r#"{"pip_end": null}"#).unwrap();
        assert_eq!(u.pip_end, Some(None));
        assert_eq!(u.pip_start, None);
        assert!(serde_json::from_str::<UpdateCorrectiveAction>(r#"{"bogus": 1}"#).is_err());
    }
}
