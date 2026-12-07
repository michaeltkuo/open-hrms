//! WP-507: compliance dashboard (RPT-9). Pure rules: which items need attention, how severe each is,
//! how the list sorts, the counts and the CSV export. No I/O; the store reads the source tables and
//! feeds the rows in here.
use std::fmt::Write as _;

use chrono::{Days, NaiveDate};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Tasks due within this many days (today included) are `due_soon`.
pub const DUE_SOON_DAYS: i64 = 7;
/// Certifications and documents expiring within this many days are `due_soon`, and listed.
pub const EXPIRY_SOON_DAYS: i64 = 30;
/// Work authorization is listed when it expires within this many days (`info` after 30 days).
pub const WORK_AUTH_HORIZON_DAYS: i64 = 90;
/// A required policy unacknowledged for more than this many days after publish is overdue.
pub const POLICY_GRACE_DAYS: i64 = 14;

/// How urgent an item is. Declaration order is the sort order: overdue first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Overdue,
    DueSoon,
    Info,
}

impl Severity {
    pub fn as_str(self) -> &'static str {
        match self {
            Severity::Overdue => "overdue",
            Severity::DueSoon => "due_soon",
            Severity::Info => "info",
        }
    }
}

/// What the item is about. Declaration order breaks ties in the sort.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemKind {
    /// Form I-9 Section 1 still open on or after the start date.
    I9Section1Missing,
    /// Form I-9 Section 2 (employer) open.
    I9Section2,
    /// State new-hire report open.
    NewHireReport,
    /// E-Verify case open where the state or headcount requires it.
    Everify,
    /// Work authorization expiry from the I-9 Section 1 answers.
    WorkAuthorizationExpiring,
    /// A certification that has expired or expires soon.
    CertificationExpiring,
    /// A required policy the worker has not acknowledged for more than the grace period.
    PolicyUnacknowledged,
    /// A document on file that expires soon.
    DocumentExpiring,
    /// An open offboarding task.
    OffboardingTask,
}

impl ItemKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ItemKind::I9Section1Missing => "i9_section1_missing",
            ItemKind::I9Section2 => "i9_section2",
            ItemKind::NewHireReport => "new_hire_report",
            ItemKind::Everify => "everify",
            ItemKind::WorkAuthorizationExpiring => "work_authorization_expiring",
            ItemKind::CertificationExpiring => "certification_expiring",
            ItemKind::PolicyUnacknowledged => "policy_unacknowledged",
            ItemKind::DocumentExpiring => "document_expiring",
            ItemKind::OffboardingTask => "offboarding_task",
        }
    }
}

/// One thing that needs attention on the dashboard.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComplianceItem {
    pub kind: ItemKind,
    pub severity: Severity,
    /// `None` for a document filed without a worker.
    pub worker_id: Option<Uuid>,
    pub worker_name: Option<String>,
    /// The date the item is judged by: task due date, expiry date, or the day a policy went overdue.
    pub due_date: Option<NaiveDate>,
    /// Short human label (the task, policy, document or certification name).
    pub title: String,
    /// Where to act on it, relative to the app root.
    pub link: String,
}

/// How many items are overdue and how many are due soon. `info` items are not counted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Counts {
    pub overdue: i64,
    pub due_soon: i64,
}

/// The dashboard: counts plus the sorted items. `GET /compliance`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComplianceReport {
    pub counts: Counts,
    pub items: Vec<ComplianceItem>,
}

/// Severity of a task judged by its due date: past is overdue, within `DUE_SOON_DAYS` is due soon,
/// later is info.
pub fn severity_for_due(due: NaiveDate, today: NaiveDate) -> Severity {
    let days_left = (due - today).num_days();
    if days_left < 0 {
        Severity::Overdue
    } else if days_left <= DUE_SOON_DAYS {
        Severity::DueSoon
    } else {
        Severity::Info
    }
}

/// Severity of an expiry date, or `None` when it expires after `horizon_days`. Expired is overdue,
/// within `EXPIRY_SOON_DAYS` is due soon, and anything later inside the horizon is info.
pub fn severity_for_expiry(
    expires_on: NaiveDate,
    today: NaiveDate,
    horizon_days: i64,
) -> Option<Severity> {
    let days_left = (expires_on - today).num_days();
    if days_left < 0 {
        Some(Severity::Overdue)
    } else if days_left <= EXPIRY_SOON_DAYS {
        Some(Severity::DueSoon)
    } else if days_left <= horizon_days {
        Some(Severity::Info)
    } else {
        None
    }
}

/// True when a required policy published on `published_on` has gone unacknowledged for more than
/// `POLICY_GRACE_DAYS` by `today`.
pub fn policy_overdue(published_on: NaiveDate, today: NaiveDate) -> bool {
    (today - published_on).num_days() > POLICY_GRACE_DAYS
}

/// The date a policy's grace period ends: publish date plus `POLICY_GRACE_DAYS`.
pub fn policy_due_date(published_on: NaiveDate) -> Option<NaiveDate> {
    published_on.checked_add_days(Days::new(POLICY_GRACE_DAYS as u64))
}

/// Overdue first, then due soon, then info. Within a severity: dated items before undated, earlier
/// dates first, then worker name, kind, and title.
pub fn sort_items(items: &mut [ComplianceItem]) {
    items.sort_by(|a, b| {
        a.severity
            .cmp(&b.severity)
            .then(a.due_date.is_none().cmp(&b.due_date.is_none()))
            .then(a.due_date.cmp(&b.due_date))
            .then_with(|| a.worker_name.cmp(&b.worker_name))
            .then(a.kind.cmp(&b.kind))
            .then_with(|| a.title.cmp(&b.title))
    });
}

/// Counts overdue and due-soon items.
pub fn counts(items: &[ComplianceItem]) -> Counts {
    let mut c = Counts::default();
    for item in items {
        match item.severity {
            Severity::Overdue => c.overdue += 1,
            Severity::DueSoon => c.due_soon += 1,
            Severity::Info => {}
        }
    }
    c
}

/// Sorts the items and wraps them with their counts.
pub fn build_report(mut items: Vec<ComplianceItem>) -> ComplianceReport {
    sort_items(&mut items);
    let counts = counts(&items);
    ComplianceReport { counts, items }
}

/// CSV export of the items, in the order given. Header: kind,severity,worker,due_date,title,link.
pub fn to_csv(items: &[ComplianceItem]) -> String {
    let mut out = String::from("kind,severity,worker,due_date,title,link\n");
    for item in items {
        let due = item
            .due_date
            .map(|d| d.format("%Y-%m-%d").to_string())
            .unwrap_or_default();
        let row = [
            item.kind.as_str(),
            item.severity.as_str(),
            item.worker_name.as_deref().unwrap_or(""),
            due.as_str(),
            item.title.as_str(),
            item.link.as_str(),
        ];
        let line = row
            .iter()
            .map(|f| csv_field(f))
            .collect::<Vec<_>>()
            .join(",");
        let _ = writeln!(out, "{line}");
    }
    out
}

/// Quotes a CSV field when it holds a comma, quote or line break, doubling any quotes.
fn csv_field(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).expect("valid test date")
    }

    fn item(
        kind: ItemKind,
        severity: Severity,
        due: Option<NaiveDate>,
        name: &str,
    ) -> ComplianceItem {
        ComplianceItem {
            kind,
            severity,
            worker_id: None,
            worker_name: Some(name.into()),
            due_date: due,
            title: "t".into(),
            link: "/x".into(),
        }
    }

    #[test]
    fn due_date_severity_table() {
        let today = d(2026, 3, 10);
        let cases = [
            (d(2026, 3, 9), Severity::Overdue),
            (d(2026, 3, 10), Severity::DueSoon),
            (d(2026, 3, 17), Severity::DueSoon),
            (d(2026, 3, 18), Severity::Info),
        ];
        for (due, want) in cases {
            assert_eq!(severity_for_due(due, today), want, "due {due}");
        }
    }

    #[test]
    fn expiry_severity_table_with_horizon() {
        let today = d(2026, 3, 10);
        let cases = [
            (d(2026, 3, 1), 30, Some(Severity::Overdue)),
            (d(2026, 3, 10), 30, Some(Severity::DueSoon)),
            (d(2026, 4, 9), 30, Some(Severity::DueSoon)),
            (d(2026, 4, 10), 30, None),
            (d(2026, 4, 10), 90, Some(Severity::Info)),
            (d(2026, 6, 8), 90, Some(Severity::Info)),
            (d(2026, 6, 9), 90, None),
        ];
        for (exp, horizon, want) in cases {
            assert_eq!(
                severity_for_expiry(exp, today, horizon),
                want,
                "expires {exp} horizon {horizon}"
            );
        }
    }

    #[test]
    fn policy_grace_is_more_than_fourteen_days() {
        let published = d(2026, 3, 1);
        assert!(!policy_overdue(published, d(2026, 3, 15)));
        assert!(policy_overdue(published, d(2026, 3, 16)));
        assert_eq!(policy_due_date(published), Some(d(2026, 3, 15)));
    }

    #[test]
    fn sorts_overdue_first_then_by_date_and_undated_last() {
        let mut items = vec![
            item(
                ItemKind::DocumentExpiring,
                Severity::DueSoon,
                Some(d(2026, 3, 12)),
                "Ana",
            ),
            item(ItemKind::OffboardingTask, Severity::Overdue, None, "Zed"),
            item(
                ItemKind::I9Section2,
                Severity::Overdue,
                Some(d(2026, 3, 2)),
                "Bo",
            ),
            item(
                ItemKind::PolicyUnacknowledged,
                Severity::Overdue,
                Some(d(2026, 3, 1)),
                "Cy",
            ),
            item(
                ItemKind::WorkAuthorizationExpiring,
                Severity::Info,
                Some(d(2026, 2, 1)),
                "Di",
            ),
        ];
        sort_items(&mut items);
        let kinds: Vec<ItemKind> = items.iter().map(|i| i.kind).collect();
        assert_eq!(
            kinds,
            vec![
                ItemKind::PolicyUnacknowledged,
                ItemKind::I9Section2,
                ItemKind::OffboardingTask,
                ItemKind::DocumentExpiring,
                ItemKind::WorkAuthorizationExpiring,
            ]
        );
    }

    #[test]
    fn counts_ignore_info() {
        let items = vec![
            item(ItemKind::I9Section2, Severity::Overdue, None, "a"),
            item(ItemKind::I9Section2, Severity::Overdue, None, "b"),
            item(ItemKind::Everify, Severity::DueSoon, None, "c"),
            item(ItemKind::Everify, Severity::Info, None, "d"),
        ];
        assert_eq!(
            counts(&items),
            Counts {
                overdue: 2,
                due_soon: 1
            }
        );
        let report = build_report(items);
        assert_eq!(
            report.counts,
            Counts {
                overdue: 2,
                due_soon: 1
            }
        );
        assert_eq!(report.items[0].severity, Severity::Overdue);
        assert_eq!(report.items[3].severity, Severity::Info);
    }

    #[test]
    fn csv_has_header_and_escapes_fields() {
        let mut it = item(
            ItemKind::DocumentExpiring,
            Severity::DueSoon,
            Some(d(2026, 3, 12)),
            "Smith, \"Ana\"",
        );
        it.title = "COI\nrenewal".into();
        let csv = to_csv(&[it]);
        let lines: Vec<&str> = csv.split('\n').collect();
        assert_eq!(lines[0], "kind,severity,worker,due_date,title,link");
        assert_eq!(
            lines[1],
            "document_expiring,due_soon,\"Smith, \"\"Ana\"\"\",2026-03-12,\"COI"
        );
        assert_eq!(lines[2], "renewal\",/x");
    }

    #[test]
    fn enum_names_are_stable() {
        assert_eq!(Severity::DueSoon.as_str(), "due_soon");
        assert_eq!(ItemKind::I9Section1Missing.as_str(), "i9_section1_missing");
        assert_eq!(ItemKind::OffboardingTask.as_str(), "offboarding_task");
    }
}
