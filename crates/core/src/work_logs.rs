//! Contractor work logs (TIME-11, WP-308). Contractors are paid for completed gigs, units or optional hours,
//! recorded separately from employee time. Pure types and rules; storage lives in `hrms-store`.
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::Result;
use crate::money::Cents;
use crate::serde_util::double_option;
use crate::time::Minutes;
use crate::validate::Validator;

/// Longest allowed description, in characters.
pub const DESCRIPTION_MAX: usize = 1000;
/// Largest allowed unit count for a `per_unit` log.
pub const QUANTITY_MAX: i64 = 1_000_000;
/// Largest allowed hours for one log: one day.
pub const MINUTES_MAX: i64 = 1440;
/// Largest allowed flat amount: one million dollars.
pub const AMOUNT_MAX: i64 = 100_000_000;

/// Where a work log is in its life. `Paid` is set only by contractor payments (WP-407).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkLogStatus {
    Submitted,
    Approved,
    Rejected,
    Paid,
}

impl WorkLogStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            WorkLogStatus::Submitted => "submitted",
            WorkLogStatus::Approved => "approved",
            WorkLogStatus::Rejected => "rejected",
            WorkLogStatus::Paid => "paid",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "submitted" => WorkLogStatus::Submitted,
            "approved" => WorkLogStatus::Approved,
            "rejected" => WorkLogStatus::Rejected,
            "paid" => WorkLogStatus::Paid,
            _ => return None,
        })
    }
}

/// One contractor work log. At least one of `quantity`, `minutes` or `amount` is set.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkLog {
    pub id: Uuid,
    pub organization_id: Uuid,
    /// Must be a contractor.
    pub worker_id: Uuid,
    pub work_date: NaiveDate,
    pub role_id: Option<Uuid>,
    /// Optional link to a scheduled shift (WP-302). Not checked: that table is not in this build.
    pub shift_id: Option<Uuid>,
    /// Optional link to a scheduled event (WP-302). Not checked: that table is not in this build.
    pub event_id: Option<Uuid>,
    pub description: String,
    /// Units completed, for `per_unit` pay.
    pub quantity: Option<i64>,
    pub minutes: Option<Minutes>,
    /// Flat amount when no agreement line applies.
    pub amount: Option<Cents>,
    pub status: WorkLogStatus,
    pub submitted_by: Uuid,
    pub decided_by: Option<Uuid>,
    pub decided_at: Option<DateTime<Utc>>,
    pub decision_note: Option<String>,
    /// The contractor payment that paid this log (WP-407). Set only when `status` is `paid`.
    pub payment_id: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct NewWorkLog {
    pub worker_id: Uuid,
    pub work_date: NaiveDate,
    pub role_id: Option<Uuid>,
    pub shift_id: Option<Uuid>,
    pub event_id: Option<Uuid>,
    pub description: String,
    pub quantity: Option<i64>,
    pub minutes: Option<Minutes>,
    pub amount: Option<Cents>,
}

/// Every field is optional; a present `null` clears a nullable field.
#[derive(Debug, Clone, Deserialize, Default)]
pub struct UpdateWorkLog {
    pub work_date: Option<NaiveDate>,
    #[serde(default, deserialize_with = "double_option")]
    pub role_id: Option<Option<Uuid>>,
    #[serde(default, deserialize_with = "double_option")]
    pub shift_id: Option<Option<Uuid>>,
    #[serde(default, deserialize_with = "double_option")]
    pub event_id: Option<Option<Uuid>>,
    pub description: Option<String>,
    #[serde(default, deserialize_with = "double_option")]
    pub quantity: Option<Option<i64>>,
    #[serde(default, deserialize_with = "double_option")]
    pub minutes: Option<Option<Minutes>>,
    #[serde(default, deserialize_with = "double_option")]
    pub amount: Option<Option<Cents>>,
}

/// Body of approve and reject. A reject must carry a note.
#[derive(Debug, Clone, Deserialize, Default)]
pub struct WorkLogDecision {
    pub note: Option<String>,
}

/// Filters for listing work logs. Dates are inclusive and compare against `work_date`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct WorkLogFilter {
    pub worker_id: Option<Uuid>,
    pub status: Option<WorkLogStatus>,
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
}

/// Checks the fields every work log must satisfy. `today` is the latest allowed work date.
pub fn validate_work_log_values(
    description: &str,
    work_date: NaiveDate,
    quantity: Option<i64>,
    minutes: Option<Minutes>,
    amount: Option<Cents>,
    today: NaiveDate,
) -> Result<()> {
    let mut v = Validator::new();
    v.required("description", description, DESCRIPTION_MAX);
    v.check(work_date <= today, "work_date", "must not be in the future");
    if let Some(q) = quantity {
        v.check(
            (1..=QUANTITY_MAX).contains(&q),
            "quantity",
            "must be between 1 and 1000000",
        );
    }
    if let Some(m) = minutes {
        v.check(
            (1..=MINUTES_MAX).contains(&m.0),
            "minutes",
            "must be between 1 and 1440",
        );
    }
    if let Some(a) = amount {
        v.check(
            (1..=AMOUNT_MAX).contains(&a.0),
            "amount",
            "must be between 1 and 100000000 cents",
        );
    }
    if quantity.is_none() && minutes.is_none() && amount.is_none() {
        v.error("_", "record at least one of quantity, minutes or amount");
    }
    v.finish()
}

pub fn validate_new_work_log(input: &NewWorkLog, today: NaiveDate) -> Result<()> {
    validate_work_log_values(
        &input.description,
        input.work_date,
        input.quantity,
        input.minutes,
        input.amount,
        today,
    )
}

/// A decision note is at most `DESCRIPTION_MAX` characters; a reject must have one.
pub fn validate_decision(note: Option<&str>, required: bool) -> Result<()> {
    let mut v = Validator::new();
    match note {
        Some(n) if required => v.required("note", n, DESCRIPTION_MAX),
        Some(n) => v.optional("note", Some(n), DESCRIPTION_MAX),
        None => v.check(!required, "note", "is required when rejecting a work log"),
    }
    v.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Error;

    fn day(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    fn fields_of(r: Result<()>) -> Vec<String> {
        match r {
            Err(Error::Validation(errs)) => errs.into_iter().map(|e| e.field).collect(),
            Err(e) => panic!("unexpected error {e:?}"),
            Ok(()) => vec![],
        }
    }

    #[test]
    fn table_of_valid_and_invalid_logs() {
        let today = day(2026, 12, 6);
        let past = day(2026, 12, 1);
        let future = day(2026, 12, 7);
        // (description, work_date, quantity, minutes, amount, expected fields)
        type Case<'a> = (
            &'a str,
            NaiveDate,
            Option<i64>,
            Option<i64>,
            Option<i64>,
            Vec<&'a str>,
        );
        let cases: Vec<Case> = vec![
            ("Logo design", past, None, Some(120), None, vec![]),
            ("Mural", past, Some(3), None, None, vec![]),
            ("Flat fee", today, None, None, Some(50_000), vec![]),
            ("", past, None, Some(60), None, vec!["description"]),
            ("   ", past, None, Some(60), None, vec!["description"]),
            ("Work", future, None, Some(60), None, vec!["work_date"]),
            ("Work", past, None, None, None, vec!["_"]),
            ("Work", past, Some(0), None, None, vec!["quantity"]),
            ("Work", past, Some(1_000_001), None, None, vec!["quantity"]),
            ("Work", past, None, Some(0), None, vec!["minutes"]),
            ("Work", past, None, Some(1441), None, vec!["minutes"]),
            ("Work", past, None, None, Some(0), vec!["amount"]),
            ("Work", past, None, None, Some(100_000_001), vec!["amount"]),
        ];
        for (desc, date, qty, mins, amount, want) in cases {
            let got = fields_of(validate_work_log_values(
                desc,
                date,
                qty,
                mins.map(Minutes),
                amount.map(Cents),
                today,
            ));
            assert_eq!(
                got, want,
                "case {desc:?} {date} {qty:?} {mins:?} {amount:?}"
            );
        }
    }

    #[test]
    fn description_limit_is_1000_characters() {
        let today = day(2026, 12, 6);
        let ok = "x".repeat(DESCRIPTION_MAX);
        let too_long = "x".repeat(DESCRIPTION_MAX + 1);
        assert!(validate_work_log_values(&ok, today, None, Some(Minutes(5)), None, today).is_ok());
        assert_eq!(
            fields_of(validate_work_log_values(
                &too_long,
                today,
                None,
                Some(Minutes(5)),
                None,
                today
            )),
            vec!["description"]
        );
    }

    #[test]
    fn decision_note_required_only_for_reject() {
        assert!(validate_decision(None, false).is_ok());
        assert_eq!(fields_of(validate_decision(None, true)), vec!["note"]);
        assert_eq!(fields_of(validate_decision(Some("  "), true)), vec!["note"]);
        assert!(validate_decision(Some("Hours do not match the call sheet"), true).is_ok());
        assert!(validate_decision(Some("   "), false).is_ok());
        let long = "x".repeat(DESCRIPTION_MAX + 1);
        assert_eq!(
            fields_of(validate_decision(Some(&long), false)),
            vec!["note"]
        );
    }

    #[test]
    fn status_round_trips() {
        for s in [
            WorkLogStatus::Submitted,
            WorkLogStatus::Approved,
            WorkLogStatus::Rejected,
            WorkLogStatus::Paid,
        ] {
            assert_eq!(WorkLogStatus::parse(s.as_str()), Some(s));
        }
        assert_eq!(WorkLogStatus::parse("void"), None);
    }

    #[test]
    fn update_null_clears_and_absent_keeps() {
        let clear: UpdateWorkLog = serde_json::from_str(r#"{"amount": null}"#).unwrap();
        assert_eq!(clear.amount, Some(None));
        let keep: UpdateWorkLog = serde_json::from_str("{}").unwrap();
        assert_eq!(keep.amount, None);
    }
}
