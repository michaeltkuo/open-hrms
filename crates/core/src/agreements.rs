//! WP-205: compensation agreements and pay lines (PRD OFR-3, OFR-7, OFR-9, "Pay resolution").
//!
//! An agreement is an immutable, versioned set of pay lines for one worker. Amendments are new versions.
//! Each pay line pays one job role (or the default line when `role_id` is absent). Warnings flag terms that
//! may breach wage law; they never block saving.
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::Result;
use crate::money::Cents;
use crate::rules::minimum_wage;
use crate::validate::{Validator, is_us_state};
use crate::workers::{FlsaStatus, WorkerType};

/// How a pay line is earned.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PayBasis {
    Hourly,
    PerEvent,
    PerShift,
    Daily,
    /// `amount` is per year.
    Salary,
    ProjectFee,
    /// Requires `unit_label`, e.g. "photo" or "page".
    PerUnit,
    /// Requires `commission_bps` and `commission_base`. `amount` is an optional base (0 = none).
    Commission,
}

impl PayBasis {
    pub fn as_str(self) -> &'static str {
        match self {
            PayBasis::Hourly => "hourly",
            PayBasis::PerEvent => "per_event",
            PayBasis::PerShift => "per_shift",
            PayBasis::Daily => "daily",
            PayBasis::Salary => "salary",
            PayBasis::ProjectFee => "project_fee",
            PayBasis::PerUnit => "per_unit",
            PayBasis::Commission => "commission",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "hourly" => PayBasis::Hourly,
            "per_event" => PayBasis::PerEvent,
            "per_shift" => PayBasis::PerShift,
            "daily" => PayBasis::Daily,
            "salary" => PayBasis::Salary,
            "project_fee" => PayBasis::ProjectFee,
            "per_unit" => PayBasis::PerUnit,
            "commission" => PayBasis::Commission,
            _ => return None,
        })
    }
}

/// Which money a commission is calculated on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommissionBase {
    Booked,
    Collected,
}

impl CommissionBase {
    pub fn as_str(self) -> &'static str {
        match self {
            CommissionBase::Booked => "booked",
            CommissionBase::Collected => "collected",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "booked" => CommissionBase::Booked,
            "collected" => CommissionBase::Collected,
            _ => return None,
        })
    }
}

/// One pay line as submitted. Fields that do not apply to the basis must be absent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PayLineInput {
    /// The job role this line pays. Absent means the default line for every other role.
    pub role_id: Option<Uuid>,
    pub basis: PayBasis,
    pub amount: Cents,
    /// `per_unit` only.
    pub unit_label: Option<String>,
    /// `commission` only. 1000 = 10.00%.
    pub commission_bps: Option<i32>,
    /// `commission` only.
    pub commission_base: Option<CommissionBase>,
    /// `commission` only. Advance against commission, at least 0.
    pub draw: Option<Cents>,
    #[serde(default)]
    pub overtime_eligible: bool,
    pub description: Option<String>,
}

/// A stored pay line.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PayLine {
    pub id: Uuid,
    pub role_id: Option<Uuid>,
    pub basis: PayBasis,
    pub amount: Cents,
    pub unit_label: Option<String>,
    pub commission_bps: Option<i32>,
    pub commission_base: Option<CommissionBase>,
    pub draw: Option<Cents>,
    pub overtime_eligible: bool,
    pub description: Option<String>,
    /// Zero-based order of the line within its agreement.
    pub position: i32,
}

/// Input for a new agreement version.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewAgreement {
    pub effective_date: NaiveDate,
    pub lines: Vec<PayLineInput>,
    pub notes: Option<String>,
}

/// One version of a worker's compensation agreement. Never edited after creation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Agreement {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub worker_id: Uuid,
    /// 1 for the first version, then 2, 3, ...
    pub version: i32,
    pub effective_date: NaiveDate,
    pub notes: Option<String>,
    /// The offer this agreement came from, when created by offer acceptance (WP-210).
    pub source_offer_id: Option<Uuid>,
    pub lines: Vec<PayLine>,
    pub created_by: Uuid,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Input for `POST /agreements/check`: the offer form asks for problems before anything is saved.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgreementCheckInput {
    pub worker_type: WorkerType,
    pub flsa_status: Option<FlsaStatus>,
    /// Two-letter state where the work happens.
    pub state: String,
    pub date: NaiveDate,
    pub lines: Vec<PayLineInput>,
}

/// Result of `check_pay_lines`. `errors` are field problems; `warnings` never block saving.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AgreementCheck {
    pub errors: Vec<crate::FieldError>,
    pub warnings: Vec<Warning>,
}

/// A term that may breach wage law or a classification rule. Shown to the admin, never blocking.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Warning {
    /// An hourly rate below the minimum wage in force for the state.
    BelowMinimumWage { line: usize, minimum: Cents },
    /// A non-exempt employee paid per event, shift, day or project without overtime eligibility.
    NeedsOvertimeHandling { line: usize },
    /// A contractor on a salary basis, which implies employee status.
    EmployeeBasisForContractor { line: usize },
}

/// Largest amount accepted on a pay line, in cents ($1,000,000.00).
const MAX_AMOUNT: i64 = 100_000_000;
const MAX_LINES: usize = 20;

/// Checks one agreement version. Field names are `lines[i].<field>` for line problems.
pub fn validate_new_agreement(a: &NewAgreement) -> Result<()> {
    let mut v = Validator::new();
    validate_lines(&mut v, &a.lines);
    v.optional("notes", a.notes.as_deref(), 4000);
    v.finish()
}

fn validate_lines(v: &mut Validator, lines: &[PayLineInput]) {
    if lines.is_empty() || lines.len() > MAX_LINES {
        v.error("lines", "must have between 1 and 20 pay lines");
    }
    let mut seen: Vec<Option<Uuid>> = Vec::new();
    for (i, l) in lines.iter().enumerate() {
        if seen.contains(&l.role_id) {
            v.error(
                &format!("lines[{i}].role_id"),
                "is already used by another pay line",
            );
        }
        seen.push(l.role_id);
        validate_line(v, i, l);
    }
}

fn validate_line(v: &mut Validator, i: usize, l: &PayLineInput) {
    let f = |name: &str| format!("lines[{i}].{name}");
    let amount = l.amount.0;
    v.check(
        (0..=MAX_AMOUNT).contains(&amount),
        &f("amount"),
        "must be between $0.00 and $1,000,000.00",
    );
    if l.basis != PayBasis::Commission {
        v.check(amount > 0, &f("amount"), "must be greater than $0.00");
    }
    v.optional(&f("description"), l.description.as_deref(), 200);

    // per_unit: a unit label is required; other bases must not have one.
    match l.basis {
        PayBasis::PerUnit => match &l.unit_label {
            Some(label) => v.required(&f("unit_label"), label, 40),
            None => v.error(&f("unit_label"), "is required for per_unit"),
        },
        _ => v.check(
            l.unit_label.is_none(),
            &f("unit_label"),
            "is only allowed for per_unit",
        ),
    }

    // commission: rate and base required, draw optional. Other bases must not have any of them.
    if l.basis == PayBasis::Commission {
        match l.commission_bps {
            Some(bps) => v.check(
                (1..=10_000).contains(&bps),
                &f("commission_bps"),
                "must be between 1 and 10000 basis points",
            ),
            None => v.error(&f("commission_bps"), "is required for commission"),
        }
        v.check(
            l.commission_base.is_some(),
            &f("commission_base"),
            "is required for commission",
        );
        if let Some(draw) = l.draw {
            v.check(!draw.is_negative(), &f("draw"), "must not be negative");
        }
    } else {
        v.check(
            l.commission_bps.is_none(),
            &f("commission_bps"),
            "is only allowed for commission",
        );
        v.check(
            l.commission_base.is_none(),
            &f("commission_base"),
            "is only allowed for commission",
        );
        v.check(
            l.draw.is_none(),
            &f("draw"),
            "is only allowed for commission",
        );
    }
}

/// The line that pays `role_id`: the line for that role, else the default line (`role_id: None`), else none.
pub fn resolve_pay_line(lines: &[PayLine], role_id: Option<Uuid>) -> Option<&PayLine> {
    lines
        .iter()
        .find(|l| l.role_id == role_id)
        .or_else(|| lines.iter().find(|l| l.role_id.is_none()))
}

/// Warnings for a set of pay lines. `state` is the work state; `on` is the date the terms take effect.
pub fn warnings(
    worker_type: WorkerType,
    flsa: Option<FlsaStatus>,
    lines: &[PayLineInput],
    state: &str,
    on: NaiveDate,
) -> Vec<Warning> {
    let minimum = minimum_wage(state, on).cents;
    let mut out = Vec::new();
    for (line, l) in lines.iter().enumerate() {
        match worker_type {
            WorkerType::Employee => {
                if l.basis == PayBasis::Hourly && l.amount < minimum {
                    out.push(Warning::BelowMinimumWage { line, minimum });
                }
                if flsa == Some(FlsaStatus::NonExempt)
                    && matches!(
                        l.basis,
                        PayBasis::PerEvent
                            | PayBasis::PerShift
                            | PayBasis::Daily
                            | PayBasis::ProjectFee
                    )
                    && !l.overtime_eligible
                {
                    out.push(Warning::NeedsOvertimeHandling { line });
                }
            }
            WorkerType::Contractor => {
                if l.basis == PayBasis::Salary {
                    out.push(Warning::EmployeeBasisForContractor { line });
                }
            }
        }
    }
    out
}

/// Pure checks for the offer form: field errors plus warnings. Role existence is checked by the store.
pub fn check_pay_lines(input: &AgreementCheckInput) -> AgreementCheck {
    let mut v = Validator::new();
    validate_lines(&mut v, &input.lines);
    if !is_us_state(&input.state) {
        v.error("state", "must be a two-letter US state code");
    }
    let errors = match v.finish() {
        Ok(()) => Vec::new(),
        Err(crate::Error::Validation(errs)) => errs,
        Err(_) => Vec::new(),
    };
    AgreementCheck {
        errors,
        warnings: warnings(
            input.worker_type,
            input.flsa_status,
            &input.lines,
            &input.state,
            input.date,
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Error;
    use crate::FieldError;

    fn day() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 1, 1).unwrap()
    }

    fn line(basis: PayBasis, amount: i64) -> PayLineInput {
        PayLineInput {
            role_id: None,
            basis,
            amount: Cents(amount),
            unit_label: None,
            commission_bps: None,
            commission_base: None,
            draw: None,
            overtime_eligible: false,
            description: None,
        }
    }

    fn agreement(lines: Vec<PayLineInput>) -> NewAgreement {
        NewAgreement {
            effective_date: day(),
            lines,
            notes: None,
        }
    }

    fn fields(r: Result<()>) -> Vec<String> {
        match r {
            Ok(()) => vec![],
            Err(Error::Validation(errs)) => {
                let mut f: Vec<String> = errs.into_iter().map(|e| e.field).collect();
                f.dedup();
                f
            }
            Err(e) => panic!("unexpected error {e:?}"),
        }
    }

    #[test]
    fn basis_and_commission_base_round_trip() {
        for b in [
            PayBasis::Hourly,
            PayBasis::PerEvent,
            PayBasis::PerShift,
            PayBasis::Daily,
            PayBasis::Salary,
            PayBasis::ProjectFee,
            PayBasis::PerUnit,
            PayBasis::Commission,
        ] {
            assert_eq!(PayBasis::parse(b.as_str()), Some(b));
        }
        assert_eq!(PayBasis::parse("bogus"), None);
        assert_eq!(
            CommissionBase::parse("collected"),
            Some(CommissionBase::Collected)
        );
        assert_eq!(CommissionBase::parse("x"), None);
    }

    /// Table: each basis with a good line and a bad line.
    #[test]
    fn validation_table_per_basis() {
        let mut cases: Vec<(&str, PayLineInput, Vec<&str>)> = vec![
            ("hourly good", line(PayBasis::Hourly, 2000), vec![]),
            (
                "hourly zero",
                line(PayBasis::Hourly, 0),
                vec!["lines[0].amount"],
            ),
            ("per_event good", line(PayBasis::PerEvent, 15000), vec![]),
            (
                "per_event negative",
                line(PayBasis::PerEvent, -1),
                vec!["lines[0].amount"],
            ),
            ("per_shift good", line(PayBasis::PerShift, 9000), vec![]),
            ("daily good", line(PayBasis::Daily, 20000), vec![]),
            ("salary good", line(PayBasis::Salary, 6000000), vec![]),
            (
                "salary over max",
                line(PayBasis::Salary, 100_000_001),
                vec!["lines[0].amount"],
            ),
            (
                "project_fee good",
                line(PayBasis::ProjectFee, 250000),
                vec![],
            ),
            (
                "project_fee zero",
                line(PayBasis::ProjectFee, 0),
                vec!["lines[0].amount"],
            ),
        ];
        let mut per_unit = line(PayBasis::PerUnit, 500);
        per_unit.unit_label = Some("photo".into());
        cases.push(("per_unit good", per_unit, vec![]));
        cases.push((
            "per_unit no label",
            line(PayBasis::PerUnit, 500),
            vec!["lines[0].unit_label"],
        ));
        let mut long_label = line(PayBasis::PerUnit, 500);
        long_label.unit_label = Some("x".repeat(41));
        cases.push((
            "per_unit long label",
            long_label,
            vec!["lines[0].unit_label"],
        ));
        let mut stray_label = line(PayBasis::Hourly, 2000);
        stray_label.unit_label = Some("photo".into());
        cases.push((
            "hourly with label",
            stray_label,
            vec!["lines[0].unit_label"],
        ));

        let mut commission = line(PayBasis::Commission, 0);
        commission.commission_bps = Some(1000);
        commission.commission_base = Some(CommissionBase::Booked);
        cases.push(("commission good, no base", commission.clone(), vec![]));
        let mut with_draw = commission.clone();
        with_draw.draw = Some(Cents(50000));
        cases.push(("commission with draw", with_draw, vec![]));
        let mut no_bps = commission.clone();
        no_bps.commission_bps = None;
        cases.push((
            "commission no rate",
            no_bps,
            vec!["lines[0].commission_bps"],
        ));
        let mut bps_over = commission.clone();
        bps_over.commission_bps = Some(10001);
        cases.push((
            "commission rate over 100%",
            bps_over,
            vec!["lines[0].commission_bps"],
        ));
        let mut no_base = commission.clone();
        no_base.commission_base = None;
        cases.push((
            "commission no base",
            no_base,
            vec!["lines[0].commission_base"],
        ));
        let mut neg_draw = commission.clone();
        neg_draw.draw = Some(Cents(-1));
        cases.push(("commission negative draw", neg_draw, vec!["lines[0].draw"]));
        let mut hourly_with_bps = line(PayBasis::Hourly, 2000);
        hourly_with_bps.commission_bps = Some(1000);
        cases.push((
            "hourly with rate",
            hourly_with_bps,
            vec!["lines[0].commission_bps"],
        ));
        let mut hourly_with_draw = line(PayBasis::Hourly, 2000);
        hourly_with_draw.draw = Some(Cents(100));
        cases.push(("hourly with draw", hourly_with_draw, vec!["lines[0].draw"]));

        for (name, l, want) in cases {
            let got = fields(validate_new_agreement(&agreement(vec![l])));
            assert_eq!(got, want, "case: {name}");
        }
    }

    #[test]
    fn line_and_notes_limits() {
        assert_eq!(
            fields(validate_new_agreement(&agreement(vec![]))),
            ["lines"]
        );
        let many: Vec<PayLineInput> = (0..21).map(|_| line(PayBasis::Hourly, 2000)).collect();
        assert!(fields(validate_new_agreement(&agreement(many))).contains(&"lines".to_string()));
        let mut a = agreement(vec![line(PayBasis::Hourly, 2000)]);
        a.notes = Some("x".repeat(4001));
        assert_eq!(fields(validate_new_agreement(&a)), ["notes"]);
        let mut d = line(PayBasis::Hourly, 2000);
        d.description = Some("x".repeat(201));
        assert_eq!(
            fields(validate_new_agreement(&agreement(vec![d]))),
            ["lines[0].description"]
        );
    }

    #[test]
    fn one_line_per_role_and_one_default() {
        let role = Uuid::from_u128(7);
        let mut by_role = line(PayBasis::PerEvent, 15000);
        by_role.role_id = Some(role);
        let default = line(PayBasis::Hourly, 2000);
        assert!(validate_new_agreement(&agreement(vec![by_role.clone(), default.clone()])).is_ok());
        assert_eq!(
            fields(validate_new_agreement(&agreement(vec![
                default.clone(),
                default.clone()
            ]))),
            ["lines[1].role_id"]
        );
        assert_eq!(
            fields(validate_new_agreement(&agreement(vec![
                by_role.clone(),
                by_role
            ]))),
            ["lines[1].role_id"]
        );
    }

    fn stored(role_id: Option<Uuid>, basis: PayBasis) -> PayLine {
        PayLine {
            id: Uuid::nil(),
            role_id,
            basis,
            amount: Cents(100),
            unit_label: None,
            commission_bps: None,
            commission_base: None,
            draw: None,
            overtime_eligible: false,
            description: None,
            position: 0,
        }
    }

    #[test]
    fn resolution_prefers_role_then_default_then_none() {
        let role = Uuid::from_u128(1);
        let other = Uuid::from_u128(2);
        let lines = vec![
            stored(Some(role), PayBasis::PerEvent),
            stored(None, PayBasis::Hourly),
        ];
        assert_eq!(
            resolve_pay_line(&lines, Some(role)).unwrap().basis,
            PayBasis::PerEvent
        );
        assert_eq!(
            resolve_pay_line(&lines, Some(other)).unwrap().basis,
            PayBasis::Hourly
        );
        assert_eq!(
            resolve_pay_line(&lines, None).unwrap().basis,
            PayBasis::Hourly
        );

        let no_default = vec![stored(Some(role), PayBasis::PerEvent)];
        assert!(resolve_pay_line(&no_default, Some(other)).is_none());
        assert!(resolve_pay_line(&no_default, None).is_none());
    }

    #[test]
    fn hourly_below_minimum_wage_warns() {
        let w = warnings(
            WorkerType::Employee,
            Some(FlsaStatus::NonExempt),
            &[line(PayBasis::Hourly, 700)],
            "FL",
            day(),
        );
        assert_eq!(
            w,
            vec![Warning::BelowMinimumWage {
                line: 0,
                minimum: Cents(1400)
            }]
        );
        // Georgia follows the federal rate.
        let ga = warnings(
            WorkerType::Employee,
            Some(FlsaStatus::NonExempt),
            &[line(PayBasis::Hourly, 700)],
            "GA",
            day(),
        );
        assert_eq!(
            ga,
            vec![Warning::BelowMinimumWage {
                line: 0,
                minimum: Cents(725)
            }]
        );
        let ok = warnings(
            WorkerType::Employee,
            Some(FlsaStatus::Exempt),
            &[line(PayBasis::Hourly, 1500)],
            "FL",
            day(),
        );
        assert!(ok.is_empty());
    }

    #[test]
    fn per_event_for_non_exempt_needs_overtime_handling() {
        let mut eligible = line(PayBasis::PerEvent, 15000);
        eligible.overtime_eligible = true;
        let w = warnings(
            WorkerType::Employee,
            Some(FlsaStatus::NonExempt),
            &[line(PayBasis::PerEvent, 15000), eligible.clone()],
            "FL",
            day(),
        );
        assert_eq!(w, vec![Warning::NeedsOvertimeHandling { line: 0 }]);
        let exempt = warnings(
            WorkerType::Employee,
            Some(FlsaStatus::Exempt),
            &[line(PayBasis::PerEvent, 15000)],
            "FL",
            day(),
        );
        assert!(exempt.is_empty());
    }

    #[test]
    fn contractor_salary_warns() {
        let w = warnings(
            WorkerType::Contractor,
            None,
            &[line(PayBasis::Salary, 6000000)],
            "FL",
            day(),
        );
        assert_eq!(w, vec![Warning::EmployeeBasisForContractor { line: 0 }]);
    }

    #[test]
    fn warning_serializes_with_kind_tag() {
        let v = serde_json::to_value(Warning::NeedsOvertimeHandling { line: 2 }).unwrap();
        assert_eq!(
            v,
            serde_json::json!({ "kind": "needs_overtime_handling", "line": 2 })
        );
    }

    #[test]
    fn check_reports_errors_and_warnings_together() {
        let input = AgreementCheckInput {
            worker_type: WorkerType::Employee,
            flsa_status: Some(FlsaStatus::NonExempt),
            state: "ZZ".into(),
            date: day(),
            lines: vec![
                line(PayBasis::Hourly, 700),
                PayLineInput {
                    role_id: Some(Uuid::from_u128(9)),
                    ..line(PayBasis::PerUnit, 500)
                },
            ],
        };
        let c = check_pay_lines(&input);
        let fields: Vec<&str> = c
            .errors
            .iter()
            .map(|e: &FieldError| e.field.as_str())
            .collect();
        assert_eq!(fields, ["lines[1].unit_label", "state"]);
        assert_eq!(c.warnings.len(), 1);
    }
}
