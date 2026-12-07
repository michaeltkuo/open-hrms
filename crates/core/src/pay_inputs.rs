//! Pay inputs (WP-405): commission sales, unit counts, bonuses, reimbursements and adjustments.
//!
//! Pay runs (WP-404) read the approved inputs for a period. Commission and unit pay themselves are
//! computed from the worker's compensation agreement by the pay run; an input only records the event.
//! See docs/engineering/v0.3-v0.5-design.md (module `pay_inputs`).
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::Result;
use crate::agreements::CommissionBase;
use crate::money::Cents;
use crate::serde_util::{double_option, trimmed_double_opt, trimmed_opt};
use crate::validate::{MAX_MONEY_CENTS, Validator};

/// Largest commission sale: $100,000,000.00 in cents.
pub const MAX_REVENUE_CENTS: i64 = 10_000_000_000;
/// Largest unit count in one input.
pub const MAX_QUANTITY: i64 = 1_000_000;
/// Most negative adjustment: -$1,000,000.00 in cents.
pub const MIN_ADJUSTMENT_CENTS: i64 = -100_000_000;
/// Longest note, in characters.
pub const MAX_NOTE_LEN: usize = 2000;
/// Reimbursement categories accepted by v1.
pub const REIMBURSEMENT_CATEGORIES: &[&str] = &["mileage", "travel", "per_diem", "other"];

/// What the input records. Stored as a JSON object with the variant name in `"type"`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum InputKind {
    /// A sale that pays commission. Commission is computed by the pay run from the agreement's
    /// commission line. `booked` uses the booking date; `collected` uses the payment date.
    CommissionSale {
        basis: CommissionBase,
        revenue: Cents,
        /// Invoice or booking id.
        reference: String,
    },
    /// A count of units (classes, shifts, deliveries) for a unit pay line.
    Units {
        role_id: Option<Uuid>,
        quantity: i64,
        unit_label: String,
    },
    /// A one-off bonus. The amount is in `PayInput::amount`. A discretionary bonus needs a note.
    Bonus { discretionary: bool },
    /// Money spent for work. The amount is in `PayInput::amount`.
    Reimbursement { category: String },
    /// A signed correction. The amount is in `PayInput::amount` and a note is required.
    Adjustment,
}

impl InputKind {
    /// The snake_case variant name, as stored in the `"type"` field.
    pub fn type_name(&self) -> &'static str {
        match self {
            InputKind::CommissionSale { .. } => "commission_sale",
            InputKind::Units { .. } => "units",
            InputKind::Bonus { .. } => "bonus",
            InputKind::Reimbursement { .. } => "reimbursement",
            InputKind::Adjustment => "adjustment",
        }
    }

    /// Kinds a worker may submit for themselves. Sales, bonuses and adjustments need PayManage.
    pub fn is_self_service(&self) -> bool {
        matches!(
            self,
            InputKind::Units { .. } | InputKind::Reimbursement { .. }
        )
    }
}

/// Where an input is in its life. Stored as TEXT with a CHECK constraint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InputStatus {
    /// Waiting for a pay manager. Editable only in this state.
    Submitted,
    /// Approved. Pay runs pick it up for its period.
    Approved,
    /// Turned down. Never paid.
    Rejected,
    /// Used by a pay run. Set by `mark_included_in_tx`.
    Included,
}

impl InputStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            InputStatus::Submitted => "submitted",
            InputStatus::Approved => "approved",
            InputStatus::Rejected => "rejected",
            InputStatus::Included => "included",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "submitted" => InputStatus::Submitted,
            "approved" => InputStatus::Approved,
            "rejected" => InputStatus::Rejected,
            "included" => InputStatus::Included,
            _ => return None,
        })
    }
}

/// One pay input, as the API returns it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PayInput {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub worker_id: Uuid,
    /// The work or sale date. For `commission_sale` with `collected` basis this is the payment date.
    pub date: NaiveDate,
    pub kind: InputKind,
    /// Required for bonus, reimbursement and adjustment. Absent for commission sales and units.
    pub amount: Option<Cents>,
    pub note: Option<String>,
    pub status: InputStatus,
    /// The pay run that used this input (WP-404), once included.
    pub pay_run_id: Option<Uuid>,
    pub created_by: Uuid,
    pub decided_by: Option<Uuid>,
    pub decided_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Body of `POST /pay-inputs`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewPayInput {
    pub worker_id: Uuid,
    pub date: NaiveDate,
    pub kind: InputKind,
    #[serde(default)]
    pub amount: Option<Cents>,
    #[serde(default, deserialize_with = "trimmed_opt")]
    pub note: Option<String>,
}

/// Body of `POST /me/pay-inputs`: the worker is the signed-in account's own worker.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewMyPayInput {
    pub date: NaiveDate,
    pub kind: InputKind,
    #[serde(default)]
    pub amount: Option<Cents>,
    #[serde(default, deserialize_with = "trimmed_opt")]
    pub note: Option<String>,
}

impl NewMyPayInput {
    /// The same input, for the given worker.
    pub fn for_worker(self, worker_id: Uuid) -> NewPayInput {
        NewPayInput {
            worker_id,
            date: self.date,
            kind: self.kind,
            amount: self.amount,
            note: self.note,
        }
    }
}

/// Body of `PATCH /pay-inputs/{id}`. Absent fields are left unchanged; `null` clears `amount` or `note`.
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct UpdatePayInput {
    pub date: Option<NaiveDate>,
    pub kind: Option<InputKind>,
    #[serde(default, deserialize_with = "double_option")]
    pub amount: Option<Option<Cents>>,
    #[serde(default, deserialize_with = "trimmed_double_opt")]
    pub note: Option<Option<String>>,
}

/// Query string of `GET /pay-inputs` and `GET /me/pay-inputs`. Dates are inclusive.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PayInputFilter {
    pub worker_id: Option<Uuid>,
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
    pub status: Option<InputStatus>,
}

/// Checks one input's fields against the rules for its kind. Pure: no database access.
///
/// Commission sales and units must not carry an amount. Bonus, reimbursement and adjustment must.
/// The agreement check (a commission line must exist) happens in the store.
pub fn validate_pay_input(
    date: NaiveDate,
    kind: &InputKind,
    amount: Option<Cents>,
    note: Option<&str>,
) -> Result<()> {
    let mut v = Validator::new();
    v.date("date", date);
    v.optional("note", note, MAX_NOTE_LEN);
    match kind {
        InputKind::CommissionSale {
            revenue, reference, ..
        } => {
            v.check(
                (1..=MAX_REVENUE_CENTS).contains(&revenue.0),
                "revenue",
                "must be between $0.01 and $100,000,000.00",
            );
            v.required("reference", reference, 200);
            v.check(
                amount.is_none(),
                "amount",
                "is not allowed for commission_sale (the pay run computes it)",
            );
        }
        InputKind::Units {
            quantity,
            unit_label,
            ..
        } => {
            v.check(
                (1..=MAX_QUANTITY).contains(quantity),
                "quantity",
                "must be between 1 and 1,000,000",
            );
            v.required("unit_label", unit_label, 50);
            v.check(
                amount.is_none(),
                "amount",
                "is not allowed for units (the pay run computes it)",
            );
        }
        InputKind::Bonus { discretionary } => {
            required_amount(&mut v, amount, 0, "must be between $0.00 and $1,000,000.00");
            if *discretionary {
                v.required("note", note.unwrap_or(""), MAX_NOTE_LEN);
            }
        }
        InputKind::Reimbursement { category } => {
            v.check(
                REIMBURSEMENT_CATEGORIES.contains(&category.as_str()),
                "category",
                "must be mileage, travel, per_diem or other",
            );
            required_amount(&mut v, amount, 0, "must be between $0.00 and $1,000,000.00");
        }
        InputKind::Adjustment => {
            required_amount(
                &mut v,
                amount,
                MIN_ADJUSTMENT_CENTS,
                "must be between -$1,000,000.00 and $1,000,000.00",
            );
            v.required("note", note.unwrap_or(""), MAX_NOTE_LEN);
        }
    }
    v.finish()
}

/// Validates a new input as submitted (see `validate_pay_input`).
pub fn validate_new_pay_input(input: &NewPayInput) -> Result<()> {
    validate_pay_input(input.date, &input.kind, input.amount, input.note.as_deref())
}

/// An amount that must be present and lie between `min` and the organization maximum.
fn required_amount(v: &mut Validator, amount: Option<Cents>, min: i64, range_message: &str) {
    match amount {
        None => v.error("amount", "is required for this kind"),
        Some(c) => v.check(
            (min..=MAX_MONEY_CENTS).contains(&c.0),
            "amount",
            range_message,
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// (name, kind, amount, note, should_pass, field that must be named when it fails)
    type Case<'a> = (
        &'static str,
        InputKind,
        Option<Cents>,
        Option<&'a str>,
        bool,
        &'static str,
    );

    fn day() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 3, 1).unwrap()
    }

    fn sale(revenue: i64, reference: &str) -> InputKind {
        InputKind::CommissionSale {
            basis: CommissionBase::Booked,
            revenue: Cents(revenue),
            reference: reference.into(),
        }
    }

    fn units(quantity: i64, label: &str) -> InputKind {
        InputKind::Units {
            role_id: None,
            quantity,
            unit_label: label.into(),
        }
    }

    #[test]
    fn validation_table() {
        let bonus = InputKind::Bonus {
            discretionary: false,
        };
        let disc = InputKind::Bonus {
            discretionary: true,
        };
        let reimb = |c: &str| InputKind::Reimbursement { category: c.into() };
        let long_note = "x".repeat(MAX_NOTE_LEN + 1);
        let cases: Vec<Case<'_>> = vec![
            ("sale ok", sale(50_000, "INV-1"), None, None, true, ""),
            (
                "sale zero revenue",
                sale(0, "INV-1"),
                None,
                None,
                false,
                "revenue",
            ),
            (
                "sale over max",
                sale(MAX_REVENUE_CENTS + 1, "INV-1"),
                None,
                None,
                false,
                "revenue",
            ),
            (
                "sale no reference",
                sale(100, "  "),
                None,
                None,
                false,
                "reference",
            ),
            (
                "sale with amount",
                sale(100, "A"),
                Some(Cents(5)),
                None,
                false,
                "amount",
            ),
            ("units ok", units(3, "classes"), None, None, true, ""),
            (
                "units zero",
                units(0, "classes"),
                None,
                None,
                false,
                "quantity",
            ),
            (
                "units over max",
                units(MAX_QUANTITY + 1, "classes"),
                None,
                None,
                false,
                "quantity",
            ),
            (
                "units no label",
                units(1, ""),
                None,
                None,
                false,
                "unit_label",
            ),
            (
                "units with amount",
                units(1, "x"),
                Some(Cents(1)),
                None,
                false,
                "amount",
            ),
            (
                "bonus ok",
                bonus.clone(),
                Some(Cents(10_000)),
                None,
                true,
                "",
            ),
            (
                "bonus no amount",
                bonus.clone(),
                None,
                None,
                false,
                "amount",
            ),
            (
                "bonus negative",
                bonus.clone(),
                Some(Cents(-1)),
                None,
                false,
                "amount",
            ),
            (
                "discretionary bonus needs note",
                disc.clone(),
                Some(Cents(100)),
                None,
                false,
                "note",
            ),
            (
                "discretionary bonus with note",
                disc,
                Some(Cents(100)),
                Some("retention"),
                true,
                "",
            ),
            (
                "reimbursement ok",
                reimb("mileage"),
                Some(Cents(4_250)),
                None,
                true,
                "",
            ),
            (
                "reimbursement bad category",
                reimb("lunch"),
                Some(Cents(4_250)),
                None,
                false,
                "category",
            ),
            (
                "reimbursement no amount",
                reimb("travel"),
                None,
                None,
                false,
                "amount",
            ),
            (
                "adjustment negative ok",
                InputKind::Adjustment,
                Some(Cents(-5_000)),
                Some("fix"),
                true,
                "",
            ),
            (
                "adjustment at floor",
                InputKind::Adjustment,
                Some(Cents(MIN_ADJUSTMENT_CENTS)),
                Some("fix"),
                true,
                "",
            ),
            (
                "adjustment below floor",
                InputKind::Adjustment,
                Some(Cents(MIN_ADJUSTMENT_CENTS - 1)),
                Some("fix"),
                false,
                "amount",
            ),
            (
                "adjustment no note",
                InputKind::Adjustment,
                Some(Cents(-5)),
                None,
                false,
                "note",
            ),
            (
                "note too long",
                bonus,
                Some(Cents(1)),
                Some(long_note.as_str()),
                false,
                "note",
            ),
        ];
        for (name, kind, amount, note, ok, field) in cases {
            let r = validate_pay_input(day(), &kind, amount, note);
            match (ok, r) {
                (true, Ok(())) => {}
                (false, Err(crate::Error::Validation(errs))) => {
                    assert!(
                        errs.iter().any(|e| e.field == field),
                        "{name}: expected error on {field}, got {errs:?}"
                    );
                }
                (expected, other) => panic!("{name}: expected ok={expected}, got {other:?}"),
            }
        }
    }

    #[test]
    fn date_outside_supported_range_is_rejected() {
        let far = NaiveDate::from_ymd_opt(1800, 1, 1).unwrap();
        assert!(
            validate_pay_input(far, &InputKind::Adjustment, Some(Cents(1)), Some("n")).is_err()
        );
    }

    #[test]
    fn kind_json_is_tagged_and_strict() {
        let k: InputKind = serde_json::from_value(json!({
            "type": "commission_sale", "basis": "collected", "revenue": 12000, "reference": "B-7"
        }))
        .unwrap();
        assert_eq!(k.type_name(), "commission_sale");
        assert_eq!(
            serde_json::to_value(&k).unwrap()["type"],
            json!("commission_sale")
        );
        assert!(serde_json::from_value::<InputKind>(json!({
            "type": "commission_sale", "basis": "collected", "revenue": 1, "reference": "x", "extra": 1
        }))
        .is_err());
        assert!(serde_json::from_value::<InputKind>(json!({"type": "tip"})).is_err());
        let adj: InputKind = serde_json::from_value(json!({"type": "adjustment"})).unwrap();
        assert_eq!(adj, InputKind::Adjustment);
    }

    #[test]
    fn new_input_rejects_unknown_fields() {
        let ok: Result<NewPayInput, _> = serde_json::from_value(json!({
            "worker_id": Uuid::nil(), "date": "2026-03-01",
            "kind": {"type": "adjustment"}, "amount": -100, "note": "  fix  "
        }));
        let input = ok.unwrap();
        assert_eq!(input.note.as_deref(), Some("fix"));
        assert!(
            serde_json::from_value::<NewPayInput>(json!({
                "worker_id": Uuid::nil(), "date": "2026-03-01",
                "kind": {"type": "adjustment"}, "status": "approved"
            }))
            .is_err()
        );
    }

    #[test]
    fn self_service_kinds_are_units_and_reimbursements() {
        assert!(units(1, "x").is_self_service());
        assert!(
            InputKind::Reimbursement {
                category: "travel".into()
            }
            .is_self_service()
        );
        assert!(!sale(1, "x").is_self_service());
        assert!(!InputKind::Adjustment.is_self_service());
    }

    #[test]
    fn status_round_trips() {
        for s in [
            InputStatus::Submitted,
            InputStatus::Approved,
            InputStatus::Rejected,
            InputStatus::Included,
        ] {
            assert_eq!(InputStatus::parse(s.as_str()), Some(s));
        }
        assert_eq!(InputStatus::parse("paid"), None);
    }
}
