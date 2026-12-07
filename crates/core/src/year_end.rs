//! Year-end center (WP-408): one tax form per worker, legal employer, tax year and kind. W-2 data comes from
//! locked pay runs (WP-404); 1099-NEC data comes from contractor payments (WP-407). The W-2 itself is filed by a
//! provider; this module tracks readiness, the filed PDF and the 1099-NEC export. Pure types and rules; storage
//! lives in `hrms-store`.
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::Result;
use crate::money::Cents;
use crate::rules::nec_1099_threshold;
use crate::validate::Validator;

/// Earliest tax year the center accepts.
pub const FIRST_TAX_YEAR: i32 = 2000;
/// Latest tax year the center accepts.
pub const LAST_TAX_YEAR: i32 = 2100;

/// Which information return a form is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FormKind {
    /// Wage and tax statement for an employee.
    W2,
    /// Nonemployee compensation for a contractor.
    Nec1099,
}

impl FormKind {
    /// The stored and API spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            FormKind::W2 => "w2",
            FormKind::Nec1099 => "nec1099",
        }
    }

    /// Inverse of `as_str`.
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "w2" => FormKind::W2,
            "nec1099" => FormKind::Nec1099,
            _ => return None,
        })
    }
}

/// Where a form is in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FormStatus {
    /// Not ready: below the threshold, missing a TIN, or not yet prepared.
    NotStarted,
    /// The data is complete and can be filed.
    DataReady,
    /// Filed with the IRS (or the provider).
    Filed,
    /// Sent to the worker. Notifies the worker.
    Delivered,
    /// A corrected form was issued.
    Corrected,
}

impl FormStatus {
    /// The stored and API spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            FormStatus::NotStarted => "not_started",
            FormStatus::DataReady => "data_ready",
            FormStatus::Filed => "filed",
            FormStatus::Delivered => "delivered",
            FormStatus::Corrected => "corrected",
        }
    }

    /// Inverse of `as_str`.
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "not_started" => FormStatus::NotStarted,
            "data_ready" => FormStatus::DataReady,
            "filed" => FormStatus::Filed,
            "delivered" => FormStatus::Delivered,
            "corrected" => FormStatus::Corrected,
            _ => return None,
        })
    }
}

/// A form that has left the preparation stage. Re-running prepare never changes it.
pub fn is_settled(status: FormStatus) -> bool {
    matches!(
        status,
        FormStatus::Filed | FormStatus::Delivered | FormStatus::Corrected
    )
}

/// Forms whose data may be exported to a 1099 filing service: everything that is ready or further along.
pub fn can_export_1099(status: FormStatus) -> bool {
    status != FormStatus::NotStarted
}

/// One tax form for one worker, legal employer and tax year.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct YearEndForm {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub tax_year: i32,
    pub legal_employer_id: Uuid,
    pub worker_id: Uuid,
    pub kind: FormKind,
    pub status: FormStatus,
    /// 1099: nonemployee compensation (box 1). W-2: gross wages from locked pay runs, excluding reimbursements.
    /// Informational for W-2s, which the provider files.
    pub box1_or_wages: Cents,
    /// The filed PDF. Attaching a tax-form document makes the form visible to the worker.
    pub document_id: Option<Uuid>,
    /// Why the form is not ready, for example "below threshold" or "missing TIN".
    pub notes: Option<String>,
    pub updated_by: Uuid,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Body of `POST /year-end/{year}/prepare`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PrepareYearEnd {
    pub legal_employer_id: Uuid,
}

/// Body of `PATCH /year-end/forms/{id}`. Sets the status and, optionally, the filed document.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateYearEndForm {
    pub status: FormStatus,
    #[serde(default)]
    pub document_id: Option<Uuid>,
}

/// Query for listing a year's forms.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct YearEndFilter {
    pub legal_employer_id: Option<Uuid>,
}

/// How many forms of one kind are in one status.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct YearEndCount {
    pub kind: FormKind,
    pub status: FormStatus,
    pub count: i64,
}

/// One worker's total for one kind across the year's forms.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerYearTotal {
    pub worker_id: Uuid,
    pub kind: FormKind,
    pub total: Cents,
}

/// The year at a glance (RPT-4): counts by kind and status, and totals by worker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct YearEndSummary {
    pub tax_year: i32,
    pub counts: Vec<YearEndCount>,
    pub totals: Vec<WorkerYearTotal>,
}

/// The tax year must be inside the range the center supports.
pub fn validate_tax_year(year: i32) -> Result<()> {
    let mut v = Validator::new();
    v.check(
        (FIRST_TAX_YEAR..=LAST_TAX_YEAR).contains(&year),
        "year",
        "must be between 2000 and 2100",
    );
    v.finish()
}

/// What a form should look like after a prepare run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedForm {
    pub status: FormStatus,
    pub notes: Option<String>,
}

/// Whether `amount` meets the reporting rule for the kind and year. A 1099-NEC needs the year's threshold
/// (`rules::nec_1099_threshold`). A W-2 needs any wages at all.
pub fn meets_threshold(kind: FormKind, tax_year: i32, amount: Cents) -> bool {
    match kind {
        FormKind::Nec1099 => amount >= nec_1099_threshold(tax_year),
        FormKind::W2 => amount > Cents(0),
    }
}

/// The status and notes for a worker's form. Data is ready only when the amount meets the rule and the worker
/// has a TIN. Otherwise the form stays `not_started` and says why.
pub fn plan_form(kind: FormKind, tax_year: i32, amount: Cents, has_tin: bool) -> PlannedForm {
    let meets = meets_threshold(kind, tax_year, amount);
    let mut notes = Vec::new();
    if !meets {
        notes.push(match kind {
            FormKind::Nec1099 => "below threshold",
            FormKind::W2 => "no wages in year",
        });
    }
    if meets && !has_tin {
        notes.push("missing TIN");
    }
    let status = if meets && has_tin {
        FormStatus::DataReady
    } else {
        FormStatus::NotStarted
    };
    PlannedForm {
        status,
        notes: (!notes.is_empty()).then(|| notes.join("; ")),
    }
}

/// An amount as the 1099 filing services expect it: dollars and cents with no sign or symbol, e.g. "1234.56".
pub fn dollars_plain(c: Cents) -> String {
    let sign = if c.0 < 0 { "-" } else { "" };
    let abs = c.0.unsigned_abs();
    format!("{sign}{}.{:02}", abs / 100, abs % 100)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kind_and_status_round_trip() {
        for k in [FormKind::W2, FormKind::Nec1099] {
            assert_eq!(FormKind::parse(k.as_str()), Some(k));
        }
        for s in [
            FormStatus::NotStarted,
            FormStatus::DataReady,
            FormStatus::Filed,
            FormStatus::Delivered,
            FormStatus::Corrected,
        ] {
            assert_eq!(FormStatus::parse(s.as_str()), Some(s));
        }
        assert_eq!(FormKind::parse("1099"), None);
        assert_eq!(FormStatus::parse("sent"), None);
    }

    #[test]
    fn nec_threshold_by_tax_year() {
        assert_eq!(nec_1099_threshold(2025), Cents(60000));
        assert_eq!(nec_1099_threshold(2026), Cents(200000));
        // Later years use the latest known value until the table gains an entry.
        assert_eq!(nec_1099_threshold(2027), Cents(200000));
        // Earlier years use the earliest entry.
        assert_eq!(nec_1099_threshold(2024), Cents(60000));
    }

    #[test]
    fn nec_meets_threshold_per_year() {
        // $700 is above the 2025 threshold but below the 2026 one.
        assert!(meets_threshold(FormKind::Nec1099, 2025, Cents(70000)));
        assert!(!meets_threshold(FormKind::Nec1099, 2026, Cents(70000)));
        assert!(meets_threshold(FormKind::Nec1099, 2026, Cents(200000)));
        assert!(!meets_threshold(FormKind::Nec1099, 2026, Cents(199999)));
    }

    #[test]
    fn plan_nec_below_threshold_is_not_started() {
        let p = plan_form(FormKind::Nec1099, 2026, Cents(150000), true);
        assert_eq!(p.status, FormStatus::NotStarted);
        assert_eq!(p.notes.as_deref(), Some("below threshold"));
    }

    #[test]
    fn plan_nec_missing_tin_is_not_started() {
        let p = plan_form(FormKind::Nec1099, 2026, Cents(250000), false);
        assert_eq!(p.status, FormStatus::NotStarted);
        assert_eq!(p.notes.as_deref(), Some("missing TIN"));
    }

    #[test]
    fn plan_nec_ready_has_no_notes() {
        let p = plan_form(FormKind::Nec1099, 2026, Cents(250000), true);
        assert_eq!(p.status, FormStatus::DataReady);
        assert_eq!(p.notes, None);
    }

    #[test]
    fn plan_w2_rules() {
        let zero = plan_form(FormKind::W2, 2026, Cents(0), true);
        assert_eq!(zero.status, FormStatus::NotStarted);
        assert_eq!(zero.notes.as_deref(), Some("no wages in year"));
        let no_tin = plan_form(FormKind::W2, 2026, Cents(500000), false);
        assert_eq!(no_tin.status, FormStatus::NotStarted);
        assert_eq!(no_tin.notes.as_deref(), Some("missing TIN"));
        let ready = plan_form(FormKind::W2, 2026, Cents(500000), true);
        assert_eq!(ready.status, FormStatus::DataReady);
    }

    #[test]
    fn settled_and_exportable() {
        assert!(!is_settled(FormStatus::DataReady));
        assert!(is_settled(FormStatus::Filed));
        assert!(is_settled(FormStatus::Delivered));
        assert!(is_settled(FormStatus::Corrected));
        assert!(!can_export_1099(FormStatus::NotStarted));
        assert!(can_export_1099(FormStatus::DataReady));
    }

    #[test]
    fn plain_dollars() {
        assert_eq!(dollars_plain(Cents(123456)), "1234.56");
        assert_eq!(dollars_plain(Cents(200000)), "2000.00");
        assert_eq!(dollars_plain(Cents(5)), "0.05");
        assert_eq!(dollars_plain(Cents(-250)), "-2.50");
    }

    #[test]
    fn tax_year_range() {
        assert!(validate_tax_year(2026).is_ok());
        assert!(validate_tax_year(1999).is_err());
        assert!(validate_tax_year(2101).is_err());
    }

    #[test]
    fn update_body_rejects_unknown_fields() {
        let ok: Result<UpdateYearEndForm, _> = serde_json::from_str(r#"{"status":"filed"}"#);
        assert!(ok.is_ok());
        let bad: Result<UpdateYearEndForm, _> =
            serde_json::from_str(r#"{"status":"filed","box1_or_wages":5}"#);
        assert!(bad.is_err());
    }
}
