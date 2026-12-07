//! Contractor payments (PRL-5, WP-407). Records what a legal employer paid a contractor, which approved work
//! logs the payment covers, and whether it counts toward the 1099-NEC total (WP-408). Pure types and rules;
//! storage lives in `hrms-store`.
use chrono::{Days, NaiveDate};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::Result;
use crate::money::Cents;
use crate::validate::Validator;

/// Longest allowed reference (check number, ACH trace), in characters.
pub const REFERENCE_MAX: usize = 100;
/// Longest allowed memo, in characters.
pub const MEMO_MAX: usize = 1000;
/// Longest allowed void reason, in characters.
pub const VOID_REASON_MAX: usize = 1000;
/// Largest allowed payment: one million dollars.
pub const AMOUNT_MAX: i64 = 100_000_000;
/// How many days after today a payment date may be.
pub const PAID_ON_FUTURE_DAYS: u64 = 7;

/// How the money moved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Method {
    Ach,
    Check,
    Card,
    Cash,
    Other,
}

impl Method {
    pub fn as_str(self) -> &'static str {
        match self {
            Method::Ach => "ach",
            Method::Check => "check",
            Method::Card => "card",
            Method::Cash => "cash",
            Method::Other => "other",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "ach" => Method::Ach,
            "check" => Method::Check,
            "card" => Method::Card,
            "cash" => Method::Cash,
            "other" => Method::Other,
            _ => return None,
        })
    }
}

/// One payment to a contractor. Voiding keeps the record; it never un-marks the work logs it paid.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ContractorPayment {
    pub id: Uuid,
    pub organization_id: Uuid,
    /// Must be a contractor in this organization.
    pub worker_id: Uuid,
    /// The paying entity.
    pub legal_employer_id: Uuid,
    pub paid_on: NaiveDate,
    pub amount: Cents,
    pub method: Method,
    pub reference: Option<String>,
    pub memo: Option<String>,
    /// Approved work logs of this worker that this payment marked paid.
    pub work_log_ids: Vec<Uuid>,
    /// Scheduled events this payment covers. Stored as given (the events table is WP-302).
    pub event_ids: Vec<Uuid>,
    /// False for reimbursements and card payments (a card payment is reported on 1099-K by the processor).
    pub reportable_1099: bool,
    pub voided: bool,
    pub void_reason: Option<String>,
    pub created_by: Uuid,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub updated_at: chrono::DateTime<chrono::Utc>,
}

/// Body of `POST /contractor-payments`. `reportable_1099` defaults to true; card payments are never reportable.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewContractorPayment {
    pub worker_id: Uuid,
    pub legal_employer_id: Uuid,
    pub paid_on: NaiveDate,
    pub amount: Cents,
    pub method: Method,
    #[serde(default)]
    pub reference: Option<String>,
    #[serde(default)]
    pub memo: Option<String>,
    #[serde(default)]
    pub work_log_ids: Vec<Uuid>,
    #[serde(default)]
    pub event_ids: Vec<Uuid>,
    #[serde(default)]
    pub reportable_1099: Option<bool>,
}

/// Body of `POST /contractor-payments/{id}/void`. The reason is required.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VoidContractorPayment {
    pub reason: Option<String>,
}

/// Filters for listing payments. Dates are inclusive and compare against `paid_on`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContractorPaymentFilter {
    pub worker_id: Option<Uuid>,
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
}

/// The 1099 flag a new payment gets. Card payments are reported by the payment network on 1099-K, so they
/// never count here. Otherwise the requested flag, defaulting to reportable.
pub fn reportable_for(method: Method, requested: Option<bool>) -> bool {
    method != Method::Card && requested.unwrap_or(true)
}

/// Whether a payment counts toward the year's 1099-NEC total: not voided and reportable.
pub fn counts_toward_1099(p: &ContractorPayment) -> bool {
    !p.voided && p.reportable_1099
}

/// Checks amount, date and free text. `today` anchors the future-date limit. Cross-record checks (the worker,
/// the paying entity, the work logs) need storage and live in `hrms-store`.
pub fn validate_new_payment(input: &NewContractorPayment, today: NaiveDate) -> Result<()> {
    let mut v = Validator::new();
    v.check(
        (1..=AMOUNT_MAX).contains(&input.amount.0),
        "amount",
        "must be between 1 and 100000000 cents",
    );
    v.date("paid_on", input.paid_on);
    let latest = today.checked_add_days(Days::new(PAID_ON_FUTURE_DAYS));
    v.check(
        latest.is_some_and(|l| input.paid_on <= l),
        "paid_on",
        "must be at most 7 days in the future",
    );
    v.optional("reference", input.reference.as_deref(), REFERENCE_MAX);
    v.optional("memo", input.memo.as_deref(), MEMO_MAX);
    v.finish()
}

/// A void reason is required and at most `VOID_REASON_MAX` characters.
pub fn validate_void_reason(reason: Option<&str>) -> Result<()> {
    let mut v = Validator::new();
    match reason {
        Some(r) => v.required("reason", r, VOID_REASON_MAX),
        None => v.error("reason", "is required"),
    }
    v.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Error;
    use chrono::Utc;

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

    fn input(paid_on: NaiveDate, amount: i64) -> NewContractorPayment {
        NewContractorPayment {
            worker_id: Uuid::nil(),
            legal_employer_id: Uuid::nil(),
            paid_on,
            amount: Cents(amount),
            method: Method::Ach,
            reference: None,
            memo: None,
            work_log_ids: vec![],
            event_ids: vec![],
            reportable_1099: None,
        }
    }

    #[test]
    fn method_round_trips_through_text() {
        for m in [
            Method::Ach,
            Method::Check,
            Method::Card,
            Method::Cash,
            Method::Other,
        ] {
            assert_eq!(Method::parse(m.as_str()), Some(m));
        }
        assert_eq!(Method::parse("wire"), None);
    }

    #[test]
    fn card_is_never_reportable_and_others_default_to_reportable() {
        let table = [
            (Method::Card, None, false),
            (Method::Card, Some(true), false),
            (Method::Ach, None, true),
            (Method::Check, Some(true), true),
            (Method::Check, Some(false), false),
            (Method::Cash, Some(true), true),
            (Method::Other, None, true),
        ];
        for (method, requested, want) in table {
            assert_eq!(
                reportable_for(method, requested),
                want,
                "{method:?} {requested:?}"
            );
        }
    }

    #[test]
    fn table_of_valid_and_invalid_payments() {
        let today = day(2026, 12, 6);
        let cases: Vec<(NewContractorPayment, Vec<&str>)> = vec![
            (input(day(2026, 12, 1), 50_000), vec![]),
            (input(today, 1), vec![]),
            (input(day(2026, 12, 13), 50_000), vec![]),
            (input(day(2026, 12, 14), 50_000), vec!["paid_on"]),
            (input(today, 0), vec!["amount"]),
            (input(today, AMOUNT_MAX + 1), vec!["amount"]),
            (input(today, AMOUNT_MAX), vec![]),
            (input(day(1899, 12, 31), 100), vec!["paid_on"]),
        ];
        for (payment, want) in cases {
            let got = fields_of(validate_new_payment(&payment, today));
            assert_eq!(got, want, "{payment:?}");
        }
    }

    #[test]
    fn reference_and_memo_length_limits() {
        let today = day(2026, 12, 6);
        let mut p = input(today, 100);
        p.reference = Some("r".repeat(REFERENCE_MAX));
        p.memo = Some("m".repeat(MEMO_MAX));
        assert!(validate_new_payment(&p, today).is_ok());
        p.reference = Some("r".repeat(REFERENCE_MAX + 1));
        assert_eq!(
            fields_of(validate_new_payment(&p, today)),
            vec!["reference"]
        );
        p.reference = None;
        p.memo = Some("m".repeat(MEMO_MAX + 1));
        assert_eq!(fields_of(validate_new_payment(&p, today)), vec!["memo"]);
    }

    #[test]
    fn void_reason_is_required() {
        assert_eq!(fields_of(validate_void_reason(None)), vec!["reason"]);
        assert_eq!(fields_of(validate_void_reason(Some("   "))), vec!["reason"]);
        assert!(validate_void_reason(Some("Entered twice")).is_ok());
        let too_long = "x".repeat(VOID_REASON_MAX + 1);
        assert_eq!(
            fields_of(validate_void_reason(Some(&too_long))),
            vec!["reason"]
        );
    }

    #[test]
    fn only_voided_and_non_reportable_payments_are_excluded_from_1099() {
        let mut p = ContractorPayment {
            id: Uuid::nil(),
            organization_id: Uuid::nil(),
            worker_id: Uuid::nil(),
            legal_employer_id: Uuid::nil(),
            paid_on: day(2026, 3, 1),
            amount: Cents(1000),
            method: Method::Ach,
            reference: None,
            memo: None,
            work_log_ids: vec![],
            event_ids: vec![],
            reportable_1099: true,
            voided: false,
            void_reason: None,
            created_by: Uuid::nil(),
            created_at: Utc::now(),
            updated_at: Utc::now(),
        };
        assert!(counts_toward_1099(&p));
        p.reportable_1099 = false;
        assert!(!counts_toward_1099(&p));
        p.reportable_1099 = true;
        p.voided = true;
        assert!(!counts_toward_1099(&p));
    }
}
