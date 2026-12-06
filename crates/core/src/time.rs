//! Shared time helpers for scheduling, time and pay (v0.3–v0.5 scaffold). See `v0.3-v0.5-design.md`.
use std::iter::Sum;
use std::ops::{Add, AddAssign, Sub};

use chrono::{DateTime, Datelike, Duration, NaiveDate, Utc};
use serde::{Deserialize, Serialize};

/// A duration in whole minutes. Serializes as a plain integer.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct Minutes(pub i64);

impl Minutes {
    /// Hours as a float, for display only. Never use floats for pay math.
    pub fn hours_f64(self) -> f64 {
        self.0 as f64 / 60.0
    }
}

impl Add for Minutes {
    type Output = Minutes;
    fn add(self, o: Minutes) -> Minutes {
        Minutes(self.0 + o.0)
    }
}

impl AddAssign for Minutes {
    fn add_assign(&mut self, o: Minutes) {
        self.0 += o.0;
    }
}

impl Sub for Minutes {
    type Output = Minutes;
    fn sub(self, o: Minutes) -> Minutes {
        Minutes(self.0 - o.0)
    }
}

impl Sum for Minutes {
    fn sum<I: Iterator<Item = Minutes>>(iter: I) -> Minutes {
        Minutes(iter.map(|m| m.0).sum())
    }
}

/// Whole minutes from `start` to `end` (negative if `end` is earlier; seconds are truncated).
pub fn minutes_between(start: DateTime<Utc>, end: DateTime<Utc>) -> Minutes {
    Minutes((end - start).num_minutes())
}

/// The calendar date of `ts` in the IANA time zone `tz` (e.g. "America/New_York"). Unknown zone → UTC date.
pub fn local_date(ts: DateTime<Utc>, tz: &str) -> NaiveDate {
    match tz.parse::<chrono_tz::Tz>() {
        Ok(zone) => ts.with_timezone(&zone).date_naive(),
        Err(_) => ts.date_naive(),
    }
}

/// The Sunday-to-Saturday workweek containing `d` (FLSA default): `(first day, last day)`.
pub fn workweek(d: NaiveDate) -> (NaiveDate, NaiveDate) {
    let back = d.weekday().num_days_from_sunday() as i64;
    let start = d - Duration::days(back);
    (start, start + Duration::days(6))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn local_date_crosses_midnight() {
        let ts = Utc.with_ymd_and_hms(2026, 7, 4, 2, 30, 0).unwrap();
        assert_eq!(
            local_date(ts, "America/New_York"),
            NaiveDate::from_ymd_opt(2026, 7, 3).unwrap()
        );
        assert_eq!(
            local_date(ts, "nope"),
            NaiveDate::from_ymd_opt(2026, 7, 4).unwrap()
        );
    }

    #[test]
    fn workweek_is_sunday_to_saturday() {
        let wed = NaiveDate::from_ymd_opt(2026, 12, 9).unwrap();
        let (s, e) = workweek(wed);
        assert_eq!(s, NaiveDate::from_ymd_opt(2026, 12, 6).unwrap());
        assert_eq!(e, NaiveDate::from_ymd_opt(2026, 12, 12).unwrap());
        assert_eq!(workweek(s).0, s);
    }

    #[test]
    fn minutes_math() {
        let a = Utc.with_ymd_and_hms(2026, 1, 1, 9, 0, 0).unwrap();
        let b = Utc.with_ymd_and_hms(2026, 1, 1, 17, 30, 59).unwrap();
        assert_eq!(minutes_between(a, b), Minutes(510));
        let total: Minutes = [Minutes(30), Minutes(45)].into_iter().sum();
        assert_eq!(total, Minutes(75));
    }
}
