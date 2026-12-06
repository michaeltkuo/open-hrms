//! WP-201: jurisdiction rules tables (federal, FL, GA). (v0.2 scaffold stub: keep these signatures.)
use chrono::NaiveDate;
use serde::Serialize;

use crate::money::Cents;

/// The minimum wage in force for a state on a date (the higher of federal and state).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MinimumWage {
    pub cents: Cents,
    pub tipped_cents: Cents,
    pub source: String,
    pub effective: NaiveDate,
}

/// Stub: always the federal rate. WP-201 replaces the body with the rules tables.
pub fn minimum_wage(_state: &str, _on: NaiveDate) -> MinimumWage {
    MinimumWage {
        cents: Cents(725),
        tipped_cents: Cents(213),
        source: "29 U.S.C. 206".into(),
        effective: NaiveDate::from_ymd_opt(2009, 7, 24).expect("valid date"),
    }
}
