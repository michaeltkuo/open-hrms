//! Small helpers for building validation errors.
use chrono::{Datelike, NaiveDate};

use crate::money::Cents;
use crate::{Error, FieldError};

/// Largest accepted money amount: $1,000,000.00 in cents.
pub const MAX_MONEY_CENTS: i64 = 100_000_000;

/// Collects field errors; call `finish()` to turn them into a `Result`.
#[derive(Default)]
pub struct Validator {
    errors: Vec<FieldError>,
}

/// True when the text holds a control character other than tab, newline or carriage return (which
/// multi-line text such as notes and template bodies needs).
fn has_control(s: &str) -> bool {
    s.chars()
        .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
}

impl Validator {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn error(&mut self, field: &str, message: &str) {
        self.errors.push(FieldError::new(field, message));
    }

    /// Fails if the trimmed value is empty, longer than `max` characters, or holds control characters.
    /// Whitespace-only input counts as empty.
    pub fn required(&mut self, field: &str, value: &str, max: usize) {
        let v = value.trim();
        if v.is_empty() {
            self.error(field, "is required");
        } else if has_control(v) {
            self.error(field, "contains control characters");
        } else if v.chars().count() > max {
            self.error(field, &format!("must be at most {max} characters"));
        }
    }

    /// Like `required` but the value may be absent.
    pub fn optional(&mut self, field: &str, value: Option<&str>, max: usize) {
        if let Some(v) = value {
            if has_control(v) {
                self.error(field, "contains control characters");
            } else if v.chars().count() > max {
                self.error(field, &format!("must be at most {max} characters"));
            }
        }
    }

    /// Fails unless the date's year is between 1900 and 2100 (inclusive).
    pub fn date(&mut self, field: &str, d: NaiveDate) {
        self.check(
            (1900..=2100).contains(&d.year()),
            field,
            "must be between 1900 and 2100",
        );
    }

    /// Fails unless the amount is between 0 and 1,000,000.00 (inclusive).
    pub fn money(&mut self, field: &str, c: Cents) {
        self.check(
            (0..=MAX_MONEY_CENTS).contains(&c.0),
            field,
            "must be between 0 and 1,000,000.00",
        );
    }

    /// Fails unless `s` is an `http://` or `https://` URL whose host contains a dot,
    /// or is `localhost`.
    pub fn url(&mut self, field: &str, s: &str) {
        self.check(is_http_url(s), field, "must be an http:// or https:// URL");
    }

    pub fn check(&mut self, ok: bool, field: &str, message: &str) {
        if !ok {
            self.error(field, message);
        }
    }

    pub fn finish(self) -> Result<(), Error> {
        if self.errors.is_empty() {
            Ok(())
        } else {
            Err(Error::Validation(self.errors))
        }
    }
}

/// Checks the scheme and host of a web URL. The host is the text after `://` up to the
/// first `/`, `?` or `#`, without any `:port` suffix.
fn is_http_url(s: &str) -> bool {
    let Some(rest) = s
        .strip_prefix("https://")
        .or_else(|| s.strip_prefix("http://"))
    else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = authority.rsplit_once(':').map_or(authority, |(h, _)| h);
    !host.is_empty() && (host.contains('.') || host == "localhost")
}

/// Two-letter US state / territory codes accepted in v1.
pub const US_STATES: &[&str] = &[
    "AL", "AK", "AZ", "AR", "CA", "CO", "CT", "DE", "DC", "FL", "GA", "HI", "ID", "IL", "IN", "IA",
    "KS", "KY", "LA", "ME", "MD", "MA", "MI", "MN", "MS", "MO", "MT", "NE", "NV", "NH", "NJ", "NM",
    "NY", "NC", "ND", "OH", "OK", "OR", "PA", "RI", "SC", "SD", "TN", "TX", "UT", "VT", "VA", "WA",
    "WV", "WI", "WY", "PR",
];

pub fn is_us_state(code: &str) -> bool {
    US_STATES.contains(&code)
}

/// Light email check: exactly one `@`, a non-empty local part, a domain that contains a `.`
/// without leading or trailing `.`, no whitespace, and at most 254 characters.
pub fn looks_like_email(s: &str) -> bool {
    if s.len() > 254 || s.chars().any(char::is_whitespace) {
        return false;
    }
    let mut parts = s.split('@');
    let (Some(local), Some(domain), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    !local.is_empty() && domain.contains('.') && !domain.starts_with('.') && !domain.ends_with('.')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn errors_of(f: impl FnOnce(&mut Validator)) -> Vec<FieldError> {
        let mut v = Validator::new();
        f(&mut v);
        match v.finish() {
            Ok(()) => Vec::new(),
            Err(Error::Validation(e)) => e,
            Err(e) => panic!("unexpected error {e:?}"),
        }
    }

    #[test]
    fn email_table() {
        let cases = [
            ("x.y@ex.co", true),
            ("a@b@example.com", false),
            ("a@b", false),
            ("@example.com", false),
            ("a@.example.com", false),
            ("a@example.com.", false),
            ("a b@example.com", false),
            ("a@exa\tmple.com", false),
            ("a@", false),
            ("plain", false),
        ];
        for (input, expected) in cases {
            assert_eq!(looks_like_email(input), expected, "{input}");
        }
        let long = format!("{}@example.com", "a".repeat(250));
        assert!(!looks_like_email(&long), "over 254 characters");
    }

    #[test]
    fn required_rejects_blank_and_control_characters() {
        assert_eq!(
            errors_of(|v| v.required("f", "   ", 10))[0].message,
            "is required"
        );
        assert_eq!(
            errors_of(|v| v.required("f", "a\0b", 10))[0].message,
            "contains control characters"
        );
        assert!(
            errors_of(|v| v.required("f", "a\nb\tc", 10)).is_empty(),
            "multi-line text is allowed"
        );
        assert!(errors_of(|v| v.required("f", " ok ", 10)).is_empty());
    }

    #[test]
    fn optional_rejects_control_characters() {
        assert!(errors_of(|v| v.optional("f", None, 5)).is_empty());
        assert!(errors_of(|v| v.optional("f", Some("ok"), 5)).is_empty());
        assert_eq!(
            errors_of(|v| v.optional("f", Some("a\u{7}"), 5))[0].message,
            "contains control characters"
        );
    }

    #[test]
    fn date_table() {
        let d = |y, m, day| NaiveDate::from_ymd_opt(y, m, day).unwrap();
        let cases = [
            (d(1900, 1, 1), true),
            (d(2100, 12, 31), true),
            (d(1899, 12, 31), false),
            (d(2101, 1, 1), false),
        ];
        for (date, ok) in cases {
            let errs = errors_of(|v| v.date("start_date", date));
            assert_eq!(errs.is_empty(), ok, "{date}");
            if !ok {
                assert_eq!(errs[0].message, "must be between 1900 and 2100");
            }
        }
    }

    #[test]
    fn money_table() {
        let cases = [
            (0, true),
            (MAX_MONEY_CENTS, true),
            (-1, false),
            (MAX_MONEY_CENTS + 1, false),
        ];
        for (cents, ok) in cases {
            let errs = errors_of(|v| v.money("default_rate", Cents(cents)));
            assert_eq!(errs.is_empty(), ok, "{cents}");
            if !ok {
                assert_eq!(errs[0].message, "must be between 0 and 1,000,000.00");
            }
        }
    }

    #[test]
    fn url_table() {
        let cases = [
            ("https://example.com/a?b=c", true),
            ("http://localhost:8080/x", true),
            ("https://sub.example.org", true),
            ("ftp://example.com", false),
            ("example.com", false),
            ("https://", false),
            ("https:///path", false),
            ("https://nodot/", false),
            ("javascript:alert(1)", false),
        ];
        for (input, expected) in cases {
            assert_eq!(is_http_url(input), expected, "{input}");
            let ok = errors_of(|v| v.url("link", input)).is_empty();
            assert_eq!(ok, expected, "{input}");
        }
    }
}
