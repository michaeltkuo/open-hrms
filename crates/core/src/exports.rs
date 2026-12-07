//! Export profiles and the pay-entry worksheet (WP-406, PRL-4): types, validation and rendering. Pure: no I/O.
//! Storage, the locked-run export and the worksheet data load live in `hrms_store::exports`.
//!
//! A profile says which columns a payroll file has, whether one row is one worker per earning code
//! (`LinePerEarning`) or one row per worker with each earning code as a column group (`RowPerWorker`), which earning
//! types map to which codes in the payroll system, and how dates print. The built-in `patriot_pay_entry` profile is a
//! best guess at Patriot's pay-entry layout; check it against the Patriot screen before relying on it.
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::Result;
use crate::money::Cents;
use crate::overtime::format_cents;
use crate::pay_calc::{EarningType, PayLineOut};
use crate::pay_runs::period_label;
use crate::signatures::html_escape;
use crate::templates::html_page;
use crate::time::Minutes;
use crate::validate::Validator;
use crate::workers::WorkerType;

/// Longest profile name, in characters.
pub const MAX_NAME: usize = 100;
/// Longest column header, in characters.
pub const MAX_HEADER: usize = 100;
/// Longest earning code, in characters.
pub const MAX_CODE: usize = 30;
/// Most columns a profile may hold.
pub const MAX_COLUMNS: usize = 30;
/// Longest date format string, in characters.
pub const MAX_DATE_FORMAT: usize = 32;
/// The date format a new profile uses unless it says otherwise.
pub const DEFAULT_DATE_FORMAT: &str = "%Y-%m-%d";

/// One field of a payroll export.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Column {
    WorkerName,
    LegalLastName,
    LegalFirstName,
    EmployeeType,
    Email,
    /// The worker's custom field `payroll_id`.
    ExternalId,
    EarningCode,
    EarningName,
    /// Decimal hours with two places.
    Hours,
    /// Dollars per hour (or per unit) as `1234.56`.
    Rate,
    /// Dollars as `1234.56`, no currency sign.
    Amount,
    PeriodStart,
    PeriodEnd,
    PayDate,
    Role,
    Memo,
}

/// One column of a profile and the header it prints under.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColumnSpec {
    pub column: Column,
    pub header: String,
}

/// How a payroll file lays out earning lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Granularity {
    /// One row per worker per earning code.
    LinePerEarning,
    /// One row per worker. Each earning code becomes a set of `Hours` and `Amount` columns.
    RowPerWorker,
}

impl Granularity {
    /// The stored and API spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            Granularity::LinePerEarning => "line_per_earning",
            Granularity::RowPerWorker => "row_per_worker",
        }
    }

    /// Inverse of `as_str`.
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "line_per_earning" => Granularity::LinePerEarning,
            "row_per_worker" => Granularity::RowPerWorker,
            _ => return None,
        })
    }
}

/// A payroll export layout. Built-in profiles have `builtin: true` and are read-only.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExportProfile {
    pub id: Uuid,
    /// The nil UUID for built-in profiles, which belong to no organization.
    pub organization_id: Uuid,
    pub name: String,
    pub columns: Vec<ColumnSpec>,
    pub granularity: Granularity,
    /// Earning type → the code the payroll system uses. An earning type with no entry uses its snake_case name.
    pub earning_codes: BTreeMap<EarningType, String>,
    /// Contractors are paid through accounts payable, so most payroll files leave them out.
    pub include_contractors: bool,
    /// A chrono format string such as `%m/%d/%Y`.
    pub date_format: String,
    pub builtin: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl ExportProfile {
    /// The code this profile uses for an earning type.
    pub fn code_for(&self, e: EarningType) -> String {
        self.earning_codes
            .get(&e)
            .cloned()
            .unwrap_or_else(|| snake_name(e))
    }
}

/// Body of `POST /export-profiles`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewExportProfile {
    pub name: String,
    pub columns: Vec<ColumnSpec>,
    pub granularity: Granularity,
    #[serde(default)]
    pub earning_codes: BTreeMap<EarningType, String>,
    #[serde(default)]
    pub include_contractors: bool,
    #[serde(default = "default_date_format")]
    pub date_format: String,
}

fn default_date_format() -> String {
    DEFAULT_DATE_FORMAT.to_string()
}

/// Body of `PATCH /export-profiles/{id}`. Omitted fields keep their value.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateExportProfile {
    pub name: Option<String>,
    pub columns: Option<Vec<ColumnSpec>>,
    pub granularity: Option<Granularity>,
    pub earning_codes: Option<BTreeMap<EarningType, String>>,
    pub include_contractors: Option<bool>,
    pub date_format: Option<String>,
}

/// One pay line of one worker in a run, with the identity and dates a payroll file needs. `line` is one
/// `PayLineOut` as stored on the run; the store fills `role_name` from the job role.
#[derive(Debug, Clone, PartialEq)]
pub struct ExportRow {
    pub worker_id: Uuid,
    pub legal_first_name: String,
    pub legal_last_name: String,
    /// "First Last" from the legal names.
    pub display_name: String,
    pub worker_type: WorkerType,
    pub email: Option<String>,
    /// The worker's custom field `payroll_id`, as text.
    pub payroll_id: Option<String>,
    pub role_name: Option<String>,
    pub line: PayLineOut,
    pub period_start: NaiveDate,
    pub period_end: NaiveDate,
    pub pay_date: NaiveDate,
}

/// Stable ids of the built-in profiles. They are not stored; the store resolves them from `builtin_profiles`.
pub const GENERIC_CSV_ID: Uuid = Uuid::from_u128(0x0406_0000_0000_0000_0000_0000_0000_0001);
/// See `GENERIC_CSV_ID`.
pub const PATRIOT_PAY_ENTRY_ID: Uuid = Uuid::from_u128(0x0406_0000_0000_0000_0000_0000_0000_0002);

/// The profiles every organization has. Listed before organization profiles.
pub fn builtin_profiles() -> Vec<ExportProfile> {
    let epoch = DateTime::<Utc>::UNIX_EPOCH;
    let spec = |column, header: &str| ColumnSpec {
        column,
        header: header.to_string(),
    };
    let generic = ExportProfile {
        id: GENERIC_CSV_ID,
        organization_id: Uuid::nil(),
        name: "Generic CSV".into(),
        columns: vec![
            spec(Column::WorkerName, "Worker"),
            spec(Column::LegalLastName, "Last name"),
            spec(Column::LegalFirstName, "First name"),
            spec(Column::EmployeeType, "Type"),
            spec(Column::Email, "Email"),
            spec(Column::ExternalId, "Payroll ID"),
            spec(Column::EarningCode, "Earning code"),
            spec(Column::EarningName, "Earning"),
            spec(Column::Hours, "Hours"),
            spec(Column::Rate, "Rate"),
            spec(Column::Amount, "Amount"),
            spec(Column::PeriodStart, "Period start"),
            spec(Column::PeriodEnd, "Period end"),
            spec(Column::PayDate, "Pay date"),
            spec(Column::Role, "Role"),
            spec(Column::Memo, "Memo"),
        ],
        granularity: Granularity::LinePerEarning,
        earning_codes: BTreeMap::new(),
        include_contractors: true,
        date_format: DEFAULT_DATE_FORMAT.into(),
        builtin: true,
        created_at: epoch,
        updated_at: epoch,
    };
    let codes: [(EarningType, &str); 15] = [
        (EarningType::Regular, "Hourly"),
        (EarningType::Overtime, "Overtime"),
        (EarningType::Salary, "Salary"),
        (EarningType::Bonus, "Bonus"),
        (EarningType::Commission, "Commission"),
        (EarningType::Reimbursement, "Reimbursement"),
        (EarningType::TimeOffPaid, "PTO"),
        (EarningType::Holiday, "Holiday"),
        (EarningType::PerEvent, "Other"),
        (EarningType::PerShift, "Other"),
        (EarningType::Daily, "Other"),
        (EarningType::ProjectFee, "Other"),
        (EarningType::PerUnit, "Other"),
        (EarningType::Adjustment, "Other"),
        (EarningType::MinimumWageMakeUp, "Other"),
    ];
    let mut earning_codes: BTreeMap<EarningType, String> =
        codes.iter().map(|(e, c)| (*e, c.to_string())).collect();
    earning_codes.insert(EarningType::Retro, "Other".into());
    let patriot = ExportProfile {
        id: PATRIOT_PAY_ENTRY_ID,
        organization_id: Uuid::nil(),
        name: "Patriot pay entry".into(),
        columns: vec![
            spec(Column::ExternalId, "Employee ID"),
            spec(Column::LegalLastName, "Last Name"),
            spec(Column::LegalFirstName, "First Name"),
            spec(Column::PayDate, "Pay Date"),
            spec(Column::Hours, "Hours"),
            spec(Column::Amount, "Amount"),
        ],
        granularity: Granularity::RowPerWorker,
        earning_codes,
        include_contractors: false,
        date_format: "%m/%d/%Y".into(),
        builtin: true,
        created_at: epoch,
        updated_at: epoch,
    };
    vec![generic, patriot]
}

/// Pure: checks a new profile.
pub fn validate_new_profile(input: &NewExportProfile) -> Result<()> {
    validate_parts(
        Some(&input.name),
        Some(&input.columns),
        Some(&input.earning_codes),
        Some(&input.date_format),
    )
}

/// Pure: checks the fields a profile update changes.
pub fn validate_update_profile(input: &UpdateExportProfile) -> Result<()> {
    validate_parts(
        input.name.as_deref(),
        input.columns.as_deref(),
        input.earning_codes.as_ref(),
        input.date_format.as_deref(),
    )
}

fn validate_parts(
    name: Option<&str>,
    columns: Option<&[ColumnSpec]>,
    codes: Option<&BTreeMap<EarningType, String>>,
    date_format: Option<&str>,
) -> Result<()> {
    let mut v = Validator::new();
    if let Some(name) = name {
        v.required("name", name, MAX_NAME);
    }
    if let Some(cols) = columns {
        v.check(
            !cols.is_empty() && cols.len() <= MAX_COLUMNS,
            "columns",
            "needs between 1 and 30 columns",
        );
        let mut seen: Vec<Column> = Vec::new();
        for c in cols {
            v.required("columns", &c.header, MAX_HEADER);
            if seen.contains(&c.column) {
                v.error("columns", "each column can appear only once");
            }
            seen.push(c.column);
        }
    }
    if let Some(codes) = codes {
        for code in codes.values() {
            v.required("earning_codes", code, MAX_CODE);
        }
    }
    if let Some(fmt) = date_format {
        v.check(
            is_valid_date_format(fmt),
            "date_format",
            "is not a date format (for example %Y-%m-%d or %m/%d/%Y)",
        );
    }
    v.finish()
}

/// True when `fmt` is a non-empty chrono format that renders a date without error.
pub fn is_valid_date_format(fmt: &str) -> bool {
    !fmt.is_empty()
        && fmt.chars().count() <= MAX_DATE_FORMAT
        && !fmt.chars().any(char::is_control)
        && NaiveDate::from_ymd_opt(2026, 1, 1).is_some_and(|d| try_format_date(d, fmt).is_some())
}

/// Renders a date with a chrono format, or `None` when the format cannot render a date.
fn try_format_date(d: NaiveDate, fmt: &str) -> Option<String> {
    let mut out = String::new();
    write!(out, "{}", d.format(fmt)).ok()?;
    Some(out)
}

/// Renders a date with the profile's format, falling back to ISO 8601 for a format that cannot render one.
fn fmt_date(d: NaiveDate, fmt: &str) -> String {
    try_format_date(d, fmt).unwrap_or_else(|| d.format("%Y-%m-%d").to_string())
}

/// The name of an earning type as the worksheet shows it.
pub fn earning_name(e: EarningType) -> &'static str {
    match e {
        EarningType::Regular => "Regular",
        EarningType::Overtime => "Overtime",
        EarningType::PerEvent => "Per event",
        EarningType::PerShift => "Per shift",
        EarningType::Daily => "Daily",
        EarningType::Salary => "Salary",
        EarningType::ProjectFee => "Project fee",
        EarningType::PerUnit => "Per unit",
        EarningType::Commission => "Commission",
        EarningType::Bonus => "Bonus",
        EarningType::Reimbursement => "Reimbursement",
        EarningType::TimeOffPaid => "Paid time off",
        EarningType::Holiday => "Holiday",
        EarningType::Adjustment => "Adjustment",
        EarningType::MinimumWageMakeUp => "Minimum wage make-up",
        EarningType::Retro => "Retro",
    }
}

/// The snake_case name of an earning type, its code when a profile does not map it.
fn snake_name(e: EarningType) -> String {
    serde_json::to_value(e)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

/// Decimal hours with two places: 450 minutes → "7.50", 20 minutes → "0.33".
pub fn format_hours(m: Minutes) -> String {
    let sign = if m.0 < 0 { "-" } else { "" };
    let hundredths = (i128::from(m.0).abs() * 100 + 30) / 60;
    format!("{sign}{}.{:02}", hundredths / 100, hundredths % 100)
}

/// Dollars and cents without a currency sign or grouping: 123456 → "1234.56".
pub fn format_amount(c: Cents) -> String {
    let v = i128::from(c.0);
    let sign = if v < 0 { "-" } else { "" };
    let abs = v.abs();
    format!("{sign}{}.{:02}", abs / 100, abs % 100)
}

fn is_identity_column(c: Column) -> bool {
    matches!(
        c,
        Column::WorkerName
            | Column::LegalLastName
            | Column::LegalFirstName
            | Column::EmployeeType
            | Column::Email
            | Column::ExternalId
            | Column::PeriodStart
            | Column::PeriodEnd
            | Column::PayDate
    )
}

/// The cell for a column that describes the worker or the period. `None` for earning-line columns.
fn identity_cell(column: Column, first: &ExportRow, fmt: &str) -> Option<String> {
    Some(match column {
        Column::WorkerName => first.display_name.clone(),
        Column::LegalLastName => first.legal_last_name.clone(),
        Column::LegalFirstName => first.legal_first_name.clone(),
        Column::EmployeeType => first.worker_type.as_str().to_string(),
        Column::Email => first.email.clone().unwrap_or_default(),
        Column::ExternalId => first.payroll_id.clone().unwrap_or_default(),
        Column::PeriodStart => fmt_date(first.period_start, fmt),
        Column::PeriodEnd => fmt_date(first.period_end, fmt),
        Column::PayDate => fmt_date(first.pay_date, fmt),
        _ => return None,
    })
}

/// Sums the minutes of the lines that have any; blank when none does.
fn hours_text(rows: &[&ExportRow]) -> String {
    let mut total: Option<i64> = None;
    for r in rows {
        if let Some(m) = r.line.minutes {
            total = Some(total.unwrap_or(0) + m.0);
        }
    }
    total.map(|m| format_hours(Minutes(m))).unwrap_or_default()
}

fn amount_text(rows: &[&ExportRow]) -> String {
    format_amount(Cents(rows.iter().map(|r| r.line.amount.0).sum()))
}

/// The shared value of a field across rows, or blank when the rows disagree.
fn shared_text(values: &[Option<String>]) -> String {
    match values.first() {
        Some(first) if values.iter().all(|v| v == first) => first.clone().unwrap_or_default(),
        _ => String::new(),
    }
}

/// Groups rows by a key, keeping the order in which each key first appears.
fn group_rows<'a, K: std::hash::Hash + Eq>(
    rows: &[&'a ExportRow],
    key: impl Fn(&ExportRow) -> K,
) -> Vec<Vec<&'a ExportRow>> {
    let mut index: std::collections::HashMap<K, usize> = std::collections::HashMap::new();
    let mut groups: Vec<Vec<&'a ExportRow>> = Vec::new();
    for &r in rows {
        let k = key(r);
        let i = *index.entry(k).or_insert_with(|| {
            groups.push(Vec::new());
            groups.len() - 1
        });
        groups[i].push(r);
    }
    groups
}

/// Rows the profile keeps: contractors only when it includes them.
fn kept_rows(profile: &ExportProfile, rows: &[ExportRow]) -> Vec<ExportRow> {
    rows.iter()
        .filter(|r| profile.include_contractors || r.worker_type != WorkerType::Contractor)
        .cloned()
        .collect()
}

/// RFC 4180 field quoting: a field with a comma, quote or line break is wrapped in quotes, quotes doubled.
pub fn csv_field(s: &str) -> String {
    if s.contains([',', '"', '\r', '\n']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

fn push_csv_row(out: &mut String, cells: &[String]) {
    let line: Vec<String> = cells.iter().map(|c| csv_field(c)).collect();
    out.push_str(&line.join(","));
    out.push_str("\r\n");
}

/// Renders a run's lines in a profile's layout as CSV (RFC 4180, CRLF line ends, header row first).
pub fn render_csv(profile: &ExportProfile, rows: &[ExportRow]) -> String {
    let rows = kept_rows(profile, rows);
    let refs: Vec<&ExportRow> = rows.iter().collect();
    let fmt = profile.date_format.as_str();
    let mut out = String::new();
    match profile.granularity {
        Granularity::LinePerEarning => {
            let headers: Vec<String> = profile.columns.iter().map(|c| c.header.clone()).collect();
            push_csv_row(&mut out, &headers);
            let groups = group_rows(&refs, |r| (r.worker_id, profile.code_for(r.line.earning)));
            for group in groups {
                let code = profile.code_for(group[0].line.earning);
                let first = group[0];
                let cells: Vec<String> = profile
                    .columns
                    .iter()
                    .map(|c| {
                        identity_cell(c.column, first, fmt)
                            .unwrap_or_else(|| line_cell(c.column, &group, &code))
                    })
                    .collect();
                push_csv_row(&mut out, &cells);
            }
        }
        Granularity::RowPerWorker => {
            let (headers, codes) = pivot_layout(profile, &refs);
            push_csv_row(&mut out, &headers);
            for worker in group_rows(&refs, |r| r.worker_id) {
                let first = worker[0];
                let mut cells: Vec<String> = profile
                    .columns
                    .iter()
                    .filter(|c| is_identity_column(c.column))
                    .map(|c| identity_cell(c.column, first, fmt).unwrap_or_default())
                    .collect();
                for code in &codes {
                    let mine: Vec<&ExportRow> = worker
                        .iter()
                        .copied()
                        .filter(|r| profile.code_for(r.line.earning) == *code)
                        .collect();
                    if profile.columns.iter().any(|c| c.column == Column::Hours) {
                        cells.push(hours_text(&mine));
                    }
                    if profile.columns.iter().any(|c| c.column == Column::Amount) {
                        cells.push(if mine.is_empty() {
                            String::new()
                        } else {
                            amount_text(&mine)
                        });
                    }
                }
                push_csv_row(&mut out, &cells);
            }
        }
    }
    out
}

/// The header row and the earning codes of a row-per-worker layout: identity columns first, then `Hours` and
/// `Amount` for each code, in the order the codes first appear by earning type.
fn pivot_layout(profile: &ExportProfile, rows: &[&ExportRow]) -> (Vec<String>, Vec<String>) {
    let earnings: BTreeSet<EarningType> = rows.iter().map(|r| r.line.earning).collect();
    let mut codes: Vec<String> = Vec::new();
    for e in earnings {
        let code = profile.code_for(e);
        if !codes.contains(&code) {
            codes.push(code);
        }
    }
    let header_of = |col: Column| {
        profile
            .columns
            .iter()
            .find(|c| c.column == col)
            .map(|c| c.header.clone())
    };
    let mut headers: Vec<String> = profile
        .columns
        .iter()
        .filter(|c| is_identity_column(c.column))
        .map(|c| c.header.clone())
        .collect();
    let hours = header_of(Column::Hours);
    let amount = header_of(Column::Amount);
    for code in &codes {
        if let Some(h) = &hours {
            headers.push(format!("{code} {h}"));
        }
        if let Some(a) = &amount {
            headers.push(format!("{code} {a}"));
        }
    }
    (headers, codes)
}

/// The cell for an earning-line column of a `LinePerEarning` row. `group` holds the lines of one worker and code.
fn line_cell(column: Column, group: &[&ExportRow], code: &str) -> String {
    match column {
        Column::EarningCode => code.to_string(),
        Column::EarningName => earning_name(group[0].line.earning).to_string(),
        Column::Hours => hours_text(group),
        Column::Rate => shared_text(
            &group
                .iter()
                .map(|r| r.line.rate.map(format_amount))
                .collect::<Vec<_>>(),
        ),
        Column::Amount => amount_text(group),
        Column::Role => shared_text(
            &group
                .iter()
                .map(|r| r.role_name.clone())
                .collect::<Vec<_>>(),
        ),
        Column::Memo => memo_text(group),
        _ => String::new(),
    }
}

/// The distinct explanations of a group's lines, joined.
fn memo_text(group: &[&ExportRow]) -> String {
    let mut seen: Vec<&str> = Vec::new();
    for r in group {
        let e = r.line.explanation.as_str();
        if !seen.contains(&e) {
            seen.push(e);
        }
    }
    seen.join("; ")
}

/// Printable pay-entry worksheet for a run: one block per worker in last-name order, each earning line with its hours,
/// rate and amount, a checkbox to tick once entered, and the run totals. `run_title` is the page title.
pub fn render_worksheet_html(run_title: &str, rows: &[ExportRow]) -> String {
    let refs: Vec<&ExportRow> = rows.iter().collect();
    let mut workers = group_rows(&refs, |r| r.worker_id);
    workers.sort_by(|a, b| {
        (
            &a[0].legal_last_name,
            &a[0].legal_first_name,
            a[0].worker_id,
        )
            .cmp(&(
                &b[0].legal_last_name,
                &b[0].legal_first_name,
                b[0].worker_id,
            ))
    });

    let mut body = String::new();
    let _ = writeln!(body, "<h1>{}</h1>", html_escape(run_title));
    body.push_str(
        "<p>Enter each line in your payroll system, then tick \"entered\". \
         Hours are decimal; amounts are in dollars.</p>\n",
    );
    let mut total_minutes: i64 = 0;
    let mut total_cents: i64 = 0;
    for worker in &workers {
        let first = worker[0];
        let id = first
            .payroll_id
            .as_deref()
            .map(|p| format!(" &middot; ID {}", html_escape(p)))
            .unwrap_or_default();
        let _ = writeln!(
            body,
            "<section>\n<h2>{}, {} <small>{}{}</small></h2>",
            html_escape(&first.legal_last_name),
            html_escape(&first.legal_first_name),
            first.worker_type.as_str(),
            id
        );
        body.push_str(
            "<table>\n<thead><tr><th>Earning</th><th>Hours</th><th>Rate</th>\
             <th>Amount</th><th>Memo</th></tr></thead>\n<tbody>\n",
        );
        for r in worker {
            let hours = r.line.minutes.map(format_hours).unwrap_or_default();
            let rate = r.line.rate.map(format_cents).unwrap_or_default();
            if let Some(m) = r.line.minutes {
                total_minutes += m.0;
            }
            total_cents += r.line.amount.0;
            let _ = writeln!(
                body,
                "<tr><td>{}</td><td class=\"num\">{}</td><td class=\"num\">{}</td>\
                 <td class=\"num\">{}</td><td>{}</td></tr>",
                earning_name(r.line.earning),
                hours,
                rate,
                format_cents(r.line.amount),
                html_escape(&r.line.explanation)
            );
        }
        let worker_minutes: i64 = worker
            .iter()
            .filter_map(|r| r.line.minutes)
            .map(|m| m.0)
            .sum();
        let worker_cents: i64 = worker.iter().map(|r| r.line.amount.0).sum();
        let _ = writeln!(
            body,
            "</tbody>\n<tfoot><tr><th>Worker total</th><td class=\"num\">{}</td><td></td>\
             <td class=\"num\">{}</td><td></td></tr></tfoot>\n</table>",
            format_hours(Minutes(worker_minutes)),
            format_cents(Cents(worker_cents))
        );
        body.push_str("<p><label><input type=\"checkbox\"> entered</label></p>\n</section>\n");
    }
    let _ = writeln!(
        body,
        "<section>\n<h2>Run totals</h2>\n<p>Workers: {}</p>\n<p>Hours: {}</p>\n<p>Amount: {}</p>\n</section>",
        workers.len(),
        format_hours(Minutes(total_minutes)),
        format_cents(Cents(total_cents))
    );
    html_page(run_title, &body)
}

/// The title a worksheet and an export file are labelled with: the period and its pay date.
pub fn run_title(period_start: NaiveDate, period_end: NaiveDate, pay_date: NaiveDate) -> String {
    format!(
        "Pay run {} (pay date {})",
        period_label(period_start, period_end),
        pay_date.format("%Y-%m-%d")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::new_id;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    fn line(
        earning: EarningType,
        minutes: Option<i64>,
        rate: Option<i64>,
        cents: i64,
    ) -> PayLineOut {
        PayLineOut {
            earning,
            role_id: None,
            minutes: minutes.map(Minutes),
            quantity: None,
            rate: rate.map(Cents),
            amount: Cents(cents),
            explanation: format!("{earning:?} line"),
            source_ids: vec![],
        }
    }

    fn row(worker: Uuid, last: &str, first: &str, kind: WorkerType, l: PayLineOut) -> ExportRow {
        ExportRow {
            worker_id: worker,
            legal_first_name: first.into(),
            legal_last_name: last.into(),
            display_name: format!("{first} {last}"),
            worker_type: kind,
            email: Some(format!("{}@example.com", first.to_lowercase())),
            payroll_id: Some("P-7".into()),
            role_name: Some("Second Shooter".into()),
            line: l,
            period_start: d(2026, 11, 1),
            period_end: d(2026, 11, 15),
            pay_date: d(2026, 11, 20),
        }
    }

    fn profile(columns: Vec<Column>, granularity: Granularity) -> ExportProfile {
        ExportProfile {
            id: new_id(),
            organization_id: new_id(),
            name: "Test".into(),
            columns: columns
                .into_iter()
                .map(|c| ColumnSpec {
                    column: c,
                    header: format!("{c:?}"),
                })
                .collect(),
            granularity,
            earning_codes: BTreeMap::new(),
            include_contractors: true,
            date_format: DEFAULT_DATE_FORMAT.into(),
            builtin: false,
            created_at: DateTime::<Utc>::UNIX_EPOCH,
            updated_at: DateTime::<Utc>::UNIX_EPOCH,
        }
    }

    #[test]
    fn hours_are_decimal_with_two_places() {
        let cases = [
            (450, "7.50"),
            (20, "0.33"),
            (0, "0.00"),
            (-90, "-1.50"),
            (60, "1.00"),
        ];
        for (m, want) in cases {
            assert_eq!(format_hours(Minutes(m)), want, "{m} minutes");
        }
    }

    #[test]
    fn amounts_have_no_sign_or_grouping() {
        assert_eq!(format_amount(Cents(123_456)), "1234.56");
        assert_eq!(format_amount(Cents(-5)), "-0.05");
        assert_eq!(format_amount(Cents(0)), "0.00");
    }

    #[test]
    fn csv_quotes_commas_quotes_and_newlines() {
        let p = profile(
            vec![Column::WorkerName, Column::Memo],
            Granularity::LinePerEarning,
        );
        let mut r = row(
            new_id(),
            "Lovelace",
            "Ada",
            WorkerType::Employee,
            line(EarningType::Regular, Some(60), Some(2500), 2500),
        );
        r.display_name = "Ada, \"the\"\nFirst".into();
        r.line.explanation = "a, b".into();
        let csv = render_csv(&p, &[r]);
        let body = csv.split("\r\n").nth(1).unwrap();
        assert_eq!(body, "\"Ada, \"\"the\"\"\nFirst\",\"a, b\"");
        assert!(csv.ends_with("\r\n"));
        assert!(csv.starts_with("WorkerName,Memo\r\n"));
    }

    #[test]
    fn line_per_earning_sums_each_code_per_worker() {
        let w = new_id();
        let p = profile(
            vec![
                Column::EarningCode,
                Column::Hours,
                Column::Rate,
                Column::Amount,
            ],
            Granularity::LinePerEarning,
        );
        let rows = vec![
            row(
                w,
                "Lovelace",
                "Ada",
                WorkerType::Employee,
                line(EarningType::Regular, Some(480), Some(2500), 20_000),
            ),
            row(
                w,
                "Lovelace",
                "Ada",
                WorkerType::Employee,
                line(EarningType::Regular, Some(30), Some(2500), 1_250),
            ),
            row(
                w,
                "Lovelace",
                "Ada",
                WorkerType::Employee,
                line(EarningType::Overtime, Some(60), Some(3750), 3_750),
            ),
        ];
        let csv = render_csv(&p, &rows);
        let lines: Vec<&str> = csv.split("\r\n").collect();
        assert_eq!(lines[0], "EarningCode,Hours,Rate,Amount");
        assert_eq!(lines[1], "regular,8.50,25.00,212.50");
        assert_eq!(lines[2], "overtime,1.00,37.50,37.50");
    }

    #[test]
    fn row_per_worker_pivots_codes_into_columns() {
        let ada = new_id();
        let grace = new_id();
        let mut custom = BTreeMap::new();
        custom.insert(EarningType::Regular, "Hourly".to_string());
        custom.insert(EarningType::Bonus, "Bonus".to_string());
        let mut p = profile(
            vec![Column::LegalLastName, Column::Hours, Column::Amount],
            Granularity::RowPerWorker,
        );
        p.earning_codes = custom;
        let rows = vec![
            row(
                ada,
                "Lovelace",
                "Ada",
                WorkerType::Employee,
                line(EarningType::Regular, Some(450), Some(2500), 18_750),
            ),
            row(
                ada,
                "Lovelace",
                "Ada",
                WorkerType::Employee,
                line(EarningType::Bonus, None, None, 5_000),
            ),
            row(
                grace,
                "Hopper",
                "Grace",
                WorkerType::Employee,
                line(EarningType::Regular, Some(120), Some(3000), 6_000),
            ),
        ];
        let csv = render_csv(&p, &rows);
        let lines: Vec<&str> = csv.split("\r\n").collect();
        assert_eq!(
            lines[0],
            "LegalLastName,Hourly Hours,Hourly Amount,Bonus Hours,Bonus Amount"
        );
        assert_eq!(lines[1], "Lovelace,7.50,187.50,,50.00");
        assert_eq!(lines[2], "Hopper,2.00,60.00,,");
    }

    #[test]
    fn contractors_are_left_out_unless_included() {
        let mut p = profile(vec![Column::WorkerName], Granularity::LinePerEarning);
        let rows = vec![
            row(
                new_id(),
                "Lovelace",
                "Ada",
                WorkerType::Employee,
                line(EarningType::Regular, Some(60), None, 100),
            ),
            row(
                new_id(),
                "Hopper",
                "Grace",
                WorkerType::Contractor,
                line(EarningType::PerUnit, None, None, 500),
            ),
        ];
        assert_eq!(render_csv(&p, &rows).matches("\r\n").count(), 3);
        p.include_contractors = false;
        assert_eq!(render_csv(&p, &rows).matches("\r\n").count(), 2);
    }

    #[test]
    fn dates_use_the_profile_format() {
        let p = ExportProfile {
            date_format: "%m/%d/%Y".into(),
            ..profile(vec![Column::PayDate], Granularity::LinePerEarning)
        };
        let rows = vec![row(
            new_id(),
            "L",
            "A",
            WorkerType::Employee,
            line(EarningType::Regular, Some(60), None, 100),
        )];
        assert_eq!(render_csv(&p, &rows).lines().nth(1), Some("11/20/2026"));
    }

    #[test]
    fn date_formats_are_checked() {
        assert!(is_valid_date_format("%Y-%m-%d"));
        assert!(is_valid_date_format("%m/%d/%Y"));
        assert!(!is_valid_date_format(""));
        assert!(!is_valid_date_format("%Q"));
        assert!(!is_valid_date_format("%H:%M"));
        assert!(!is_valid_date_format(&"%Y".repeat(20)));
    }

    #[test]
    fn profile_validation_table() {
        let good = NewExportProfile {
            name: "Payroll".into(),
            columns: vec![ColumnSpec {
                column: Column::Amount,
                header: "Amount".into(),
            }],
            granularity: Granularity::LinePerEarning,
            earning_codes: BTreeMap::new(),
            include_contractors: false,
            date_format: DEFAULT_DATE_FORMAT.into(),
        };
        assert!(validate_new_profile(&good).is_ok());
        let no_name = NewExportProfile {
            name: "  ".into(),
            ..good.clone()
        };
        assert!(validate_new_profile(&no_name).is_err());
        let no_columns = NewExportProfile {
            columns: vec![],
            ..good.clone()
        };
        assert!(validate_new_profile(&no_columns).is_err());
        let dup = NewExportProfile {
            columns: vec![
                ColumnSpec {
                    column: Column::Amount,
                    header: "A".into(),
                },
                ColumnSpec {
                    column: Column::Amount,
                    header: "B".into(),
                },
            ],
            ..good.clone()
        };
        assert!(validate_new_profile(&dup).is_err());
        let bad_date = NewExportProfile {
            date_format: "%Q".into(),
            ..good
        };
        assert!(validate_new_profile(&bad_date).is_err());
        let empty_patch = UpdateExportProfile::default();
        assert!(validate_update_profile(&empty_patch).is_ok());
    }

    #[test]
    fn builtins_are_read_only_and_patriot_maps_codes() {
        let b = builtin_profiles();
        assert_eq!(b.len(), 2);
        assert!(b.iter().all(|p| p.builtin));
        assert_ne!(GENERIC_CSV_ID, PATRIOT_PAY_ENTRY_ID);
        let patriot = b.iter().find(|p| p.id == PATRIOT_PAY_ENTRY_ID).unwrap();
        assert_eq!(patriot.granularity, Granularity::RowPerWorker);
        assert_eq!(patriot.code_for(EarningType::Regular), "Hourly");
        assert_eq!(patriot.code_for(EarningType::TimeOffPaid), "PTO");
        assert_eq!(patriot.code_for(EarningType::Retro), "Other");
        let generic = b.iter().find(|p| p.id == GENERIC_CSV_ID).unwrap();
        assert_eq!(generic.code_for(EarningType::Retro), "retro");
    }

    #[test]
    fn worksheet_lists_every_worker_with_totals() {
        let ada = new_id();
        let grace = new_id();
        let rows = vec![
            row(
                grace,
                "Hopper",
                "Grace",
                WorkerType::Contractor,
                line(EarningType::PerUnit, None, None, 50_000),
            ),
            row(
                ada,
                "Lovelace",
                "Ada",
                WorkerType::Employee,
                line(EarningType::Regular, Some(450), Some(2500), 18_750),
            ),
            row(
                ada,
                "Lovelace",
                "Ada",
                WorkerType::Employee,
                line(EarningType::Overtime, Some(60), Some(3750), 3_750),
            ),
        ];
        let html = render_worksheet_html("Pay run <Nov>", &rows);
        assert!(html.contains("Lovelace, Ada"));
        assert!(html.contains("Hopper, Grace"));
        assert!(html.contains("Pay run &lt;Nov&gt;"));
        assert!(html.contains("Workers: 2"));
        assert!(html.contains("Amount: $725.00"));
        assert!(html.contains("Hours: 8.50"));
        assert_eq!(html.matches("type=\"checkbox\"").count(), 2);
        assert!(html.find("Hopper").unwrap() < html.find("Lovelace").unwrap());
    }

    #[test]
    fn worksheet_escapes_worker_names() {
        let mut r = row(
            new_id(),
            "<script>",
            "Ada",
            WorkerType::Employee,
            line(EarningType::Regular, Some(60), None, 100),
        );
        r.legal_last_name = "<script>".into();
        let html = render_worksheet_html("t", &[r]);
        assert!(!html.contains("<script>"));
        assert!(html.contains("&lt;script&gt;"));
    }
}
