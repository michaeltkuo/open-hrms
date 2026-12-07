//! Report tables, CSV rendering and the pure rules behind the reports (WP-506, RPT-1..6).
//! No I/O lives here: the store builds the rows, this module shapes and formats them.
use chrono::{Datelike, NaiveDate};
use serde::Serialize;
use serde_json::Value;

use crate::money::Cents;
use crate::time::Minutes;
use crate::{Error, FieldError, Result};

/// A report result: named columns and rows of JSON cells. Served as `{columns, rows}` or CSV.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Table {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Value>>,
}

impl Table {
    /// An empty table with the given column names.
    pub fn new(columns: &[&str]) -> Self {
        Table {
            columns: columns.iter().map(|c| c.to_string()).collect(),
            rows: Vec::new(),
        }
    }

    /// Appends one row. The caller keeps the row aligned with `columns`.
    pub fn push(&mut self, row: Vec<Value>) {
        self.rows.push(row);
    }
}

/// Quotes one CSV field (RFC 4180): wrapped in double quotes when it holds a comma, a quote, a
/// line break or leading/trailing spaces; inner quotes are doubled.
pub fn csv_escape(s: &str) -> String {
    let needs_quotes = s.contains(['"', ',', '\n', '\r']) || s.starts_with(' ') || s.ends_with(' ');
    if needs_quotes {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

/// One CSV cell: `null` is empty, strings are escaped, numbers and booleans are written as-is.
pub fn csv_cell(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => csv_escape(s),
        other => other.to_string(),
    }
}

/// Renders a table as CSV with a header row and `\n` line endings.
pub fn to_csv(t: &Table) -> String {
    let mut out = String::new();
    out.push_str(
        &t.columns
            .iter()
            .map(|c| csv_escape(c))
            .collect::<Vec<_>>()
            .join(","),
    );
    out.push('\n');
    for row in &t.rows {
        out.push_str(&row.iter().map(csv_cell).collect::<Vec<_>>().join(","));
        out.push('\n');
    }
    out
}

/// The grouping of the `hours` report (`group_by` query parameter).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupBy {
    Worker,
    Role,
    Location,
    Event,
    Period,
}

impl GroupBy {
    /// Parses the query value. Absent means `worker`. Unknown values are a validation error.
    pub fn parse(s: Option<&str>) -> Result<Self> {
        Ok(match s.map(str::trim) {
            None | Some("") | Some("worker") => GroupBy::Worker,
            Some("role") => GroupBy::Role,
            Some("location") => GroupBy::Location,
            Some("event") => GroupBy::Event,
            Some("period") => GroupBy::Period,
            Some(_) => {
                return Err(Error::Validation(vec![FieldError::new(
                    "group_by",
                    "must be one of worker, role, location, event, period",
                )]));
            }
        })
    }

    /// The snake_case name, used as the first column header.
    pub fn as_str(self) -> &'static str {
        match self {
            GroupBy::Worker => "worker",
            GroupBy::Role => "role",
            GroupBy::Location => "location",
            GroupBy::Event => "event",
            GroupBy::Period => "period",
        }
    }
}

/// Checks that a date range is given and not reversed. Returns `(from, to)`.
pub fn check_range(
    from: Option<NaiveDate>,
    to: Option<NaiveDate>,
) -> Result<(NaiveDate, NaiveDate)> {
    let mut fields = Vec::new();
    if from.is_none() {
        fields.push(FieldError::new("from", "is required (YYYY-MM-DD)"));
    }
    if to.is_none() {
        fields.push(FieldError::new("to", "is required (YYYY-MM-DD)"));
    }
    if let (Some(f), Some(t)) = (from, to)
        && t < f
    {
        fields.push(FieldError::new("to", "must be on or after from"));
    }
    match (from, to) {
        (Some(f), Some(t)) if fields.is_empty() => Ok((f, t)),
        _ => Err(Error::Validation(fields)),
    }
}

/// The first day of the month containing `d`.
pub fn month_start(d: NaiveDate) -> NaiveDate {
    NaiveDate::from_ymd_opt(d.year(), d.month(), 1).expect("first of a month is valid")
}

/// The last day of the month containing `d`.
pub fn month_end(d: NaiveDate) -> NaiveDate {
    let (y, m) = if d.month() == 12 {
        (d.year() + 1, 1)
    } else {
        (d.year(), d.month() + 1)
    };
    NaiveDate::from_ymd_opt(y, m, 1)
        .expect("first of a month is valid")
        .pred_opt()
        .expect("a day before the first of a month exists")
}

/// The first day of every month from the one containing `from` through the one containing `to`.
pub fn months_in(from: NaiveDate, to: NaiveDate) -> Vec<NaiveDate> {
    let mut out = Vec::new();
    let mut cur = month_start(from);
    let last = month_start(to);
    while cur <= last {
        out.push(cur);
        cur = month_end(cur)
            .succ_opt()
            .expect("a day after a month end exists");
    }
    out
}

/// Turnover for one month: terminations ÷ average headcount (of the month's start and end), as a
/// percentage rounded to one decimal. `None` when the average headcount is zero.
pub fn turnover_pct(terminations: i64, headcount_start: i64, headcount_end: i64) -> Option<f64> {
    let avg = (headcount_start + headcount_end) as f64 / 2.0;
    if avg <= 0.0 {
        return None;
    }
    Some(round1(terminations as f64 / avg * 100.0))
}

fn round1(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}

/// Scheduled labor cost of one shift: `minutes × headcount × hourly rate`, rounded half up to a cent.
pub fn scheduled_cost(minutes: Minutes, headcount: i64, hourly_rate: Cents) -> Cents {
    let total = minutes.0 * headcount * hourly_rate.0;
    Cents((total + 30).div_euclid(60))
}

/// Minutes as decimal hours, rounded to two places.
pub fn hours_value(minutes: i64) -> f64 {
    (minutes as f64 / 60.0 * 100.0).round() / 100.0
}

/// The tax form a worker's earnings are reported on. Employees get W-2; contractors get 1099-NEC.
pub fn tax_form(worker_type: &str) -> &'static str {
    match worker_type {
        "contractor" => "1099-NEC",
        _ => "W-2",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn d(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    #[test]
    fn csv_quoting_table() {
        let cases = [
            ("plain", "plain"),
            ("a,b", "\"a,b\""),
            ("say \"hi\"", "\"say \"\"hi\"\"\""),
            ("line\nbreak", "\"line\nbreak\""),
            ("cr\rhere", "\"cr\rhere\""),
            (" padded", "\" padded\""),
            ("", ""),
        ];
        for (input, want) in cases {
            assert_eq!(csv_escape(input), want, "input {input:?}");
        }
    }

    #[test]
    fn csv_cells_by_json_type() {
        assert_eq!(csv_cell(&Value::Null), "");
        assert_eq!(csv_cell(&json!("x, y")), "\"x, y\"");
        assert_eq!(csv_cell(&json!(42)), "42");
        assert_eq!(csv_cell(&json!(1.5)), "1.5");
        assert_eq!(csv_cell(&json!(true)), "true");
    }

    #[test]
    fn to_csv_writes_header_and_rows() {
        let mut t = Table::new(&["name", "amount"]);
        t.push(vec![json!("Ann, B"), json!(1000)]);
        t.push(vec![Value::Null, json!(0)]);
        assert_eq!(to_csv(&t), "name,amount\n\"Ann, B\",1000\n,0\n");
    }

    #[test]
    fn group_by_parse_table() {
        let cases = [
            (None, Ok(GroupBy::Worker)),
            (Some(""), Ok(GroupBy::Worker)),
            (Some("worker"), Ok(GroupBy::Worker)),
            (Some("role"), Ok(GroupBy::Role)),
            (Some("location"), Ok(GroupBy::Location)),
            (Some("event"), Ok(GroupBy::Event)),
            (Some("period"), Ok(GroupBy::Period)),
            (Some("shift"), Err(())),
        ];
        for (input, want) in cases {
            let got = GroupBy::parse(input).map_err(|_| ());
            assert_eq!(got, want, "input {input:?}");
        }
        assert_eq!(GroupBy::Period.as_str(), "period");
    }

    #[test]
    fn range_requires_both_dates_and_order() {
        assert!(check_range(Some(d("2026-01-01")), Some(d("2026-01-31"))).is_ok());
        assert!(check_range(Some(d("2026-01-01")), Some(d("2026-01-01"))).is_ok());
        for (f, t) in [
            (None, Some(d("2026-01-31"))),
            (Some(d("2026-01-01")), None),
            (None, None),
            (Some(d("2026-02-01")), Some(d("2026-01-31"))),
        ] {
            match check_range(f, t) {
                Err(Error::Validation(_)) => {}
                other => panic!("expected validation error for {f:?}..{t:?}, got {other:?}"),
            }
        }
    }

    #[test]
    fn month_bounds_and_iteration() {
        assert_eq!(month_end(d("2026-02-10")), d("2026-02-28"));
        assert_eq!(month_end(d("2028-02-01")), d("2028-02-29"));
        assert_eq!(month_end(d("2026-12-05")), d("2026-12-31"));
        assert_eq!(month_start(d("2026-07-19")), d("2026-07-01"));
        assert_eq!(
            months_in(d("2026-11-15"), d("2027-01-03")),
            vec![d("2026-11-01"), d("2026-12-01"), d("2027-01-01")]
        );
        assert_eq!(
            months_in(d("2026-03-01"), d("2026-03-31")),
            vec![d("2026-03-01")]
        );
    }

    #[test]
    fn turnover_table() {
        let cases = [
            // (terminations, start, end, want)
            (1, 9, 11, Some(10.0)),
            (0, 5, 5, Some(0.0)),
            (2, 0, 0, None),
            (1, 2, 3, Some(40.0)),
            (1, 1, 2, Some(66.7)),
        ];
        for (t, s, e, want) in cases {
            assert_eq!(turnover_pct(t, s, e), want, "t={t} s={s} e={e}");
        }
    }

    #[test]
    fn scheduled_cost_rounds_half_up() {
        // 8 h × 2 people × $20.00/h = $320.00
        assert_eq!(scheduled_cost(Minutes(480), 2, Cents(2000)), Cents(32000));
        // 10 min × $1.00/h = 16.67 cents → 17
        assert_eq!(scheduled_cost(Minutes(10), 1, Cents(100)), Cents(17));
        // 10 min × $1.00/h × 1 = 16.67 → 17; 5 min → 8.33 → 8
        assert_eq!(scheduled_cost(Minutes(5), 1, Cents(100)), Cents(8));
        assert_eq!(scheduled_cost(Minutes(0), 3, Cents(5000)), Cents(0));
    }

    #[test]
    fn hours_and_tax_forms() {
        assert_eq!(hours_value(90), 1.5);
        assert_eq!(hours_value(100), 1.67);
        assert_eq!(tax_form("employee"), "W-2");
        assert_eq!(tax_form("contractor"), "1099-NEC");
    }
}
