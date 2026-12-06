//! WP-207: bulk CSV import of workers (PPL-7). Pure parsing and mapping, no database.
//!
//! `parse` reads CSV text and maps its headers to our field names through a `Profile`.
//! `row_to_input` turns one parsed row into typed values. The store (`hrms_store::imports`) runs the
//! worker rules, duplicate checks and writes.
use std::collections::BTreeMap;
use std::fmt;

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

use crate::workers::{FlsaStatus, WorkerType};
use crate::{Error, FieldError, Result};

/// Our importable fields. Keys used in mappings.
pub const FIELDS: &[&str] = &[
    "legal_first_name",
    "legal_middle_name",
    "legal_last_name",
    "preferred_name",
    "email",
    "phone",
    "address_line1",
    "address_line2",
    "city",
    "state",
    "postal_code",
    "worker_type",
    "flsa_status",
    "business_name",
    "start_date",
    "location_name",
    "department_name",
    "tin",
    "date_of_birth",
];

/// Fields whose columns the file must have. Every other column may be absent.
pub const MANDATORY_FIELDS: &[&str] = &["legal_first_name", "legal_last_name"];

/// The most data rows one import accepts.
pub const MAX_ROWS: usize = 5000;

/// Name of the built-in profile whose headers equal our field names.
pub const OPEN_HRMS: &str = "open_hrms";
/// Name of the built-in profile for Patriot Software's employee export.
/// Best guess at that export's headers and date format; not verified against a real export.
pub const PATRIOT_EMPLOYEES: &str = "patriot_employees";

/// A column mapping: our field name → CSV header, plus the date format for dates in the file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    pub name: String,
    pub mapping: BTreeMap<String, String>,
    pub date_format: String,
}

/// The built-in profiles. `open_hrms` uses our field names as headers. `patriot_employees` is a best
/// guess at Patriot Software's employee export (dates as `%m/%d/%Y`), not checked against a real file.
pub fn builtin_profiles() -> Vec<Profile> {
    let open_hrms = FIELDS
        .iter()
        .map(|f| (f.to_string(), f.to_string()))
        .collect();
    let patriot: [(&str, &str); 14] = [
        ("legal_first_name", "First Name"),
        ("legal_middle_name", "Middle Name"),
        ("legal_last_name", "Last Name"),
        ("email", "Email"),
        ("phone", "Phone"),
        ("address_line1", "Address 1"),
        ("address_line2", "Address 2"),
        ("city", "City"),
        ("state", "State"),
        ("postal_code", "Zip"),
        ("start_date", "Hire Date"),
        ("tin", "SSN"),
        ("date_of_birth", "Birth Date"),
        ("worker_type", "Employee Type"),
    ];
    vec![
        Profile {
            name: OPEN_HRMS.into(),
            mapping: open_hrms,
            date_format: "%Y-%m-%d".into(),
        },
        Profile {
            name: PATRIOT_EMPLOYEES.into(),
            mapping: patriot
                .iter()
                .map(|(f, h)| (f.to_string(), h.to_string()))
                .collect(),
            date_format: "%m/%d/%Y".into(),
        },
    ]
}

/// One built-in profile by name.
pub fn builtin_profile(name: &str) -> Option<Profile> {
    builtin_profiles().into_iter().find(|p| p.name == name)
}

/// One data row after header mapping. `row` is 1-based and counts data rows only (not the header).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedRow {
    pub row: usize,
    /// Trimmed cell text keyed by our field name. Empty cells are present as "".
    pub values: BTreeMap<String, String>,
}

/// Checks a mapping: keys must be importable fields, values must be non-empty headers, and the
/// mandatory fields must be mapped.
pub fn validate_mapping(mapping: &BTreeMap<String, String>) -> Result<()> {
    let mut errs = Vec::new();
    for (field, header) in mapping {
        if !FIELDS.contains(&field.as_str()) {
            errs.push(FieldError::new(
                "mapping",
                format!("{field} is not an importable field"),
            ));
        }
        if header.trim().is_empty() {
            errs.push(FieldError::new(
                "mapping",
                format!("{field} needs a CSV header"),
            ));
        }
    }
    for field in MANDATORY_FIELDS {
        if !mapping.contains_key(*field) {
            errs.push(FieldError::new(
                "mapping",
                format!("{field} must be mapped"),
            ));
        }
    }
    if errs.is_empty() {
        Ok(())
    } else {
        Err(Error::Validation(errs))
    }
}

/// Whether `fmt` is a strftime pattern that formats a date and reads it back unchanged.
fn date_format_ok(fmt: &str) -> bool {
    use chrono::format::{Item, StrftimeItems};
    if fmt.is_empty() || StrftimeItems::new(fmt).any(|i| matches!(i, Item::Error)) {
        return false;
    }
    let Some(sample) = NaiveDate::from_ymd_opt(2025, 3, 4) else {
        return false;
    };
    let shown = sample.format(fmt).to_string();
    NaiveDate::parse_from_str(&shown, fmt) == Ok(sample)
}

/// Checks a saved profile before it is stored: name, date format and mapping.
pub fn validate_profile(
    name: &str,
    mapping: &BTreeMap<String, String>,
    date_format: &str,
) -> Result<()> {
    let mut errs = Vec::new();
    if name.trim().is_empty() {
        errs.push(FieldError::new("name", "is required"));
    }
    if name.chars().count() > 100 {
        errs.push(FieldError::new("name", "must be at most 100 characters"));
    }
    if !date_format_ok(date_format) {
        errs.push(FieldError::new(
            "date_format",
            "must be a date format like %m/%d/%Y",
        ));
    }
    if let Err(Error::Validation(mut e)) = validate_mapping(mapping) {
        errs.append(&mut e);
    }
    if errs.is_empty() {
        Ok(())
    } else {
        Err(Error::Validation(errs))
    }
}

fn csv_error(e: csv::Error) -> Error {
    Error::Validation(vec![FieldError::new(
        "csv",
        format!("cannot read CSV: {e}"),
    )])
}

/// Parses CSV text (header row required, BOM stripped, at most `MAX_ROWS` data rows) and maps its
/// headers to fields. Fails when a mandatory field's column is missing; the message names the
/// missing headers. Optional columns that are absent are simply left out of every row.
pub fn parse(csv_text: &str, profile: &Profile) -> Result<Vec<ParsedRow>> {
    validate_mapping(&profile.mapping)?;
    let text = csv_text.strip_prefix('\u{feff}').unwrap_or(csv_text);
    let mut reader = csv::ReaderBuilder::new()
        .has_headers(true)
        .flexible(true)
        .from_reader(text.as_bytes());
    let headers: Vec<String> = reader
        .headers()
        .map_err(csv_error)?
        .iter()
        .map(|h| h.trim().to_string())
        .collect();

    let mut missing = Vec::new();
    for field in MANDATORY_FIELDS {
        let header = &profile.mapping[*field];
        if !headers.iter().any(|h| h == header.trim()) {
            missing.push(header.trim().to_string());
        }
    }
    if !missing.is_empty() {
        return Err(Error::Validation(vec![FieldError::new(
            "csv",
            format!("missing required column(s): {}", missing.join(", ")),
        )]));
    }

    // Mapped fields that have a column in this file: (our field, column index).
    let columns: Vec<(&str, usize)> = profile
        .mapping
        .iter()
        .filter_map(|(field, header)| {
            headers
                .iter()
                .position(|h| h == header.trim())
                .map(|i| (field.as_str(), i))
        })
        .collect();

    let mut rows = Vec::new();
    for rec in reader.records() {
        let rec = rec.map_err(csv_error)?;
        if rows.len() == MAX_ROWS {
            return Err(Error::Validation(vec![FieldError::new(
                "csv",
                format!("at most {MAX_ROWS} data rows per import"),
            )]));
        }
        let values = columns
            .iter()
            .map(|(field, i)| {
                (
                    field.to_string(),
                    rec.get(*i).unwrap_or("").trim().to_string(),
                )
            })
            .collect();
        rows.push(ParsedRow {
            row: rows.len() + 1,
            values,
        });
    }
    Ok(rows)
}

/// One row, typed. Built by `row_to_input`; every field is one of `FIELDS`.
///
/// `Debug` is redacted for `tin` and `date_of_birth`, so they cannot reach logs by accident.
#[derive(Clone, PartialEq)]
pub struct RowInput {
    pub legal_first_name: String,
    pub legal_middle_name: Option<String>,
    pub legal_last_name: String,
    pub preferred_name: Option<String>,
    pub email: Option<String>,
    pub phone: Option<String>,
    pub address_line1: Option<String>,
    pub address_line2: Option<String>,
    pub city: Option<String>,
    pub state: Option<String>,
    pub postal_code: Option<String>,
    pub worker_type: WorkerType,
    pub flsa_status: Option<FlsaStatus>,
    pub business_name: Option<String>,
    pub start_date: Option<NaiveDate>,
    pub location_name: Option<String>,
    pub department_name: Option<String>,
    /// Nine digits, no dashes ("123456789"). Stored as an SSN.
    pub tin: Option<String>,
    pub date_of_birth: Option<NaiveDate>,
}

impl fmt::Debug for RowInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RowInput")
            .field("legal_first_name", &self.legal_first_name)
            .field("legal_last_name", &self.legal_last_name)
            .field("email", &self.email)
            .field("worker_type", &self.worker_type)
            .field("tin", &"<redacted>")
            .field("date_of_birth", &"<redacted>")
            .finish_non_exhaustive()
    }
}

/// Non-empty trimmed cell text, or `None`.
fn text(row: &ParsedRow, field: &str) -> Option<String> {
    row.values
        .get(field)
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn push(errs: &mut Vec<(String, String)>, field: &str, message: impl Into<String>) {
    errs.push((field.to_string(), message.into()));
}

fn parse_date(
    row: &ParsedRow,
    field: &str,
    format: &str,
    errs: &mut Vec<(String, String)>,
) -> Option<NaiveDate> {
    let v = text(row, field)?;
    match NaiveDate::parse_from_str(&v, format) {
        Ok(d) => Some(d),
        Err(_) => {
            push(
                errs,
                field,
                format!("must be a date in the format {format}"),
            );
            None
        }
    }
}

/// "123-45-6789" or "123456789" → "123456789".
fn ssn_digits(v: &str) -> Option<String> {
    let b = v.as_bytes();
    let formatted = b.len() == 11
        && b[3] == b'-'
        && b[6] == b'-'
        && b.iter()
            .enumerate()
            .all(|(i, c)| i == 3 || i == 6 || c.is_ascii_digit());
    if formatted {
        Some(v.replace('-', ""))
    } else if b.len() == 9 && b.iter().all(u8::is_ascii_digit) {
        Some(v.to_string())
    } else {
        None
    }
}

/// Turns one parsed row into typed inputs. Trims text, treats "" as absent, maps worker type and
/// FLSA synonyms (case-insensitive), parses dates with the profile's format, and normalizes the SSN.
/// Missing `worker_type` uses `default_type`. Returns every field error in the row.
pub fn row_to_input(
    row: &ParsedRow,
    profile: &Profile,
    default_type: WorkerType,
) -> std::result::Result<RowInput, Vec<(String, String)>> {
    let mut errs = Vec::new();

    let legal_first_name = text(row, "legal_first_name");
    if legal_first_name.is_none() {
        push(&mut errs, "legal_first_name", "is required");
    }
    let legal_last_name = text(row, "legal_last_name");
    if legal_last_name.is_none() {
        push(&mut errs, "legal_last_name", "is required");
    }

    let worker_type = match text(row, "worker_type") {
        None => default_type,
        Some(v) => match v.to_ascii_lowercase().as_str() {
            "employee" | "w2" | "w-2" => WorkerType::Employee,
            "contractor" | "1099" => WorkerType::Contractor,
            _ => {
                push(
                    &mut errs,
                    "worker_type",
                    "must be employee (W-2) or contractor (1099)",
                );
                default_type
            }
        },
    };

    let flsa_status =
        text(row, "flsa_status").and_then(|v| match v.to_ascii_lowercase().as_str() {
            "exempt" => Some(FlsaStatus::Exempt),
            "non_exempt" | "non-exempt" | "nonexempt" => Some(FlsaStatus::NonExempt),
            _ => {
                push(&mut errs, "flsa_status", "must be exempt or non_exempt");
                None
            }
        });

    let tin = text(row, "tin").and_then(|v| match ssn_digits(&v) {
        Some(d) => Some(d),
        None => {
            push(
                &mut errs,
                "tin",
                "must be an SSN like 123-45-6789 or 9 digits",
            );
            None
        }
    });

    let start_date = parse_date(row, "start_date", &profile.date_format, &mut errs);
    let date_of_birth = parse_date(row, "date_of_birth", &profile.date_format, &mut errs);

    if !errs.is_empty() {
        return Err(errs);
    }
    Ok(RowInput {
        legal_first_name: legal_first_name.unwrap_or_default(),
        legal_middle_name: text(row, "legal_middle_name"),
        legal_last_name: legal_last_name.unwrap_or_default(),
        preferred_name: text(row, "preferred_name"),
        email: text(row, "email"),
        phone: text(row, "phone"),
        address_line1: text(row, "address_line1"),
        address_line2: text(row, "address_line2"),
        city: text(row, "city"),
        state: text(row, "state"),
        postal_code: text(row, "postal_code"),
        worker_type,
        flsa_status,
        business_name: text(row, "business_name"),
        start_date,
        location_name: text(row, "location_name"),
        department_name: text(row, "department_name"),
        tin,
        date_of_birth,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open() -> Profile {
        builtin_profile(OPEN_HRMS).unwrap()
    }

    fn patriot() -> Profile {
        builtin_profile(PATRIOT_EMPLOYEES).unwrap()
    }

    fn one_row(csv: &str, profile: &Profile) -> ParsedRow {
        parse(csv, profile).unwrap().remove(0)
    }

    #[test]
    fn bom_is_stripped_and_headers_mapped() {
        let csv = "\u{feff}legal_first_name,legal_last_name,email\n Ana , Lopez ,ana@example.com\n";
        let rows = parse(csv, &open()).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].row, 1);
        assert_eq!(rows[0].values["legal_first_name"], "Ana");
        assert_eq!(rows[0].values["legal_last_name"], "Lopez");
        assert_eq!(rows[0].values["email"], "ana@example.com");
    }

    #[test]
    fn missing_mandatory_header_is_an_error_naming_it() {
        let csv = "email\na@example.com\n";
        let Err(Error::Validation(errs)) = parse(csv, &open()) else {
            panic!("expected a validation error")
        };
        assert_eq!(errs[0].field, "csv");
        assert!(errs[0].message.contains("legal_first_name"));
        assert!(errs[0].message.contains("legal_last_name"));
    }

    #[test]
    fn missing_optional_header_is_fine() {
        let csv = "legal_first_name,legal_last_name\nAna,Lopez\n";
        let rows = parse(csv, &open()).unwrap();
        assert!(!rows[0].values.contains_key("email"));
        let input = row_to_input(&rows[0], &open(), WorkerType::Employee).unwrap();
        assert_eq!(input.email, None);
    }

    #[test]
    fn patriot_dates_use_month_first_format() {
        let csv = "First Name,Last Name,Hire Date,Birth Date,Employee Type,SSN\n\
                   Ana,Lopez,03/04/2025,12/31/1990,W-2,123-45-6789\n";
        let row = one_row(csv, &patriot());
        let input = row_to_input(&row, &patriot(), WorkerType::Contractor).unwrap();
        assert_eq!(input.start_date, NaiveDate::from_ymd_opt(2025, 3, 4));
        assert_eq!(input.date_of_birth, NaiveDate::from_ymd_opt(1990, 12, 31));
        assert_eq!(input.worker_type, WorkerType::Employee);
    }

    #[test]
    fn patriot_rejects_iso_dates() {
        let csv = "First Name,Last Name,Hire Date\nAna,Lopez,2025-03-04\n";
        let row = one_row(csv, &patriot());
        let errs = row_to_input(&row, &patriot(), WorkerType::Employee).unwrap_err();
        assert_eq!(errs[0].0, "start_date");
    }

    #[test]
    fn ssn_formats() {
        for raw in ["123-45-6789", "123456789"] {
            let csv = format!("legal_first_name,legal_last_name,tin\nAna,Lopez,{raw}\n");
            let row = one_row(&csv, &open());
            let input = row_to_input(&row, &open(), WorkerType::Employee).unwrap();
            assert_eq!(input.tin.as_deref(), Some("123456789"), "input {raw}");
        }
        for raw in ["12-345678", "123-456-789", "12345678a"] {
            let csv = format!("legal_first_name,legal_last_name,tin\nAna,Lopez,{raw}\n");
            let row = one_row(&csv, &open());
            let errs = row_to_input(&row, &open(), WorkerType::Employee).unwrap_err();
            assert_eq!(errs[0].0, "tin", "input {raw}");
        }
    }

    #[test]
    fn worker_type_synonyms_and_default() {
        let cases = [
            ("employee", WorkerType::Employee),
            ("W2", WorkerType::Employee),
            ("w-2", WorkerType::Employee),
            ("Contractor", WorkerType::Contractor),
            ("1099", WorkerType::Contractor),
            ("", WorkerType::Contractor),
        ];
        for (raw, want) in cases {
            let csv =
                format!("legal_first_name,legal_last_name,worker_type\nAna,Lopez,\"{raw}\"\n");
            let row = one_row(&csv, &open());
            let input = row_to_input(&row, &open(), WorkerType::Contractor).unwrap();
            assert_eq!(input.worker_type, want, "value {raw:?}");
        }
        let csv = "legal_first_name,legal_last_name,worker_type\nAna,Lopez,temp\n";
        let row = one_row(csv, &open());
        let errs = row_to_input(&row, &open(), WorkerType::Employee).unwrap_err();
        assert_eq!(errs[0].0, "worker_type");
    }

    #[test]
    fn flsa_synonyms() {
        for (raw, want) in [
            ("exempt", FlsaStatus::Exempt),
            ("non_exempt", FlsaStatus::NonExempt),
            ("Non-Exempt", FlsaStatus::NonExempt),
            ("NONEXEMPT", FlsaStatus::NonExempt),
        ] {
            let csv = format!("legal_first_name,legal_last_name,flsa_status\nAna,Lopez,{raw}\n");
            let row = one_row(&csv, &open());
            let input = row_to_input(&row, &open(), WorkerType::Employee).unwrap();
            assert_eq!(input.flsa_status, Some(want), "value {raw}");
        }
    }

    #[test]
    fn required_names_and_bad_dates_list_every_field() {
        let csv = "legal_first_name,legal_last_name,start_date\n ,,2025/03/04\n";
        let row = one_row(csv, &open());
        let errs = row_to_input(&row, &open(), WorkerType::Employee).unwrap_err();
        let fields: Vec<_> = errs.iter().map(|(f, _)| f.as_str()).collect();
        assert_eq!(
            fields,
            ["legal_first_name", "legal_last_name", "start_date"]
        );
    }

    #[test]
    fn debug_redacts_sensitive_values() {
        let csv = "legal_first_name,legal_last_name,tin\nAna,Lopez,123456789\n";
        let row = one_row(csv, &open());
        let input = row_to_input(&row, &open(), WorkerType::Employee).unwrap();
        let shown = format!("{input:?}");
        assert!(!shown.contains("123456789"));
        assert!(shown.contains("redacted"));
    }

    #[test]
    fn row_limit_is_enforced() {
        let mut csv = String::from("legal_first_name,legal_last_name\n");
        for _ in 0..=MAX_ROWS {
            csv.push_str("Ana,Lopez\n");
        }
        let Err(Error::Validation(errs)) = parse(&csv, &open()) else {
            panic!("expected a validation error")
        };
        assert!(errs[0].message.contains("5000"));
    }

    #[test]
    fn mapping_rules() {
        let mut bad = open();
        bad.mapping.insert("favorite_color".into(), "Color".into());
        bad.mapping.remove("legal_last_name");
        let Err(Error::Validation(errs)) = validate_mapping(&bad.mapping) else {
            panic!()
        };
        let msgs: Vec<_> = errs.iter().map(|e| e.message.as_str()).collect();
        assert!(msgs.iter().any(|m| m.contains("not an importable field")));
        assert!(
            msgs.iter()
                .any(|m| m.contains("legal_last_name must be mapped"))
        );
    }

    #[test]
    fn saved_profile_rules() {
        let mapping = open().mapping;
        assert!(validate_profile("Acme", &mapping, "%d.%m.%Y").is_ok());
        for bad_format in ["%Q", "%Y-%m", ""] {
            let Err(Error::Validation(errs)) = validate_profile("Acme", &mapping, bad_format)
            else {
                panic!("format {bad_format:?} should fail")
            };
            assert_eq!(errs[0].field, "date_format", "format {bad_format:?}");
        }
        let Err(Error::Validation(errs)) = validate_profile("  ", &mapping, "%Y-%m-%d") else {
            panic!()
        };
        assert_eq!(errs[0].field, "name");
    }

    #[test]
    fn builtins_are_valid() {
        for p in builtin_profiles() {
            assert!(validate_mapping(&p.mapping).is_ok(), "{}", p.name);
        }
    }
}
