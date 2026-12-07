//! WP-504: training and certifications (TRN-1..3).
//!
//! Training items are the catalog (a course or a certification). Records are completions with an
//! optional proof document. Assignments ask a worker to complete an item by a due date. Pure rules
//! here: expiry dates, the standing of each required item, and reminder thresholds.
use chrono::{DateTime, Duration, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::Result;
use crate::serde_util::{trimmed_double_opt, trimmed_opt};
use crate::validate::Validator;

/// A certificate is "expiring soon" when it expires within this many days (inclusive).
pub const EXPIRING_SOON_DAYS: i64 = 30;

/// Days before expiry at which a reminder is sent. Each threshold is sent once per record.
pub const REMINDER_DAYS: [i64; 2] = [30, 7];

/// Largest accepted `within_days` for the expiring list.
pub const MAX_WITHIN_DAYS: i64 = 3650;

/// Whether an item is a course or a certification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemKind {
    Training,
    Certification,
}

impl ItemKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ItemKind::Training => "training",
            ItemKind::Certification => "certification",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "training" => Some(ItemKind::Training),
            "certification" => Some(ItemKind::Certification),
            _ => None,
        }
    }
}

/// Lifecycle of an assignment. `open` until a matching completion closes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssignmentStatus {
    Open,
    Done,
    Cancelled,
}

impl AssignmentStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            AssignmentStatus::Open => "open",
            AssignmentStatus::Done => "done",
            AssignmentStatus::Cancelled => "cancelled",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "open" => Some(AssignmentStatus::Open),
            "done" => Some(AssignmentStatus::Done),
            "cancelled" => Some(AssignmentStatus::Cancelled),
            _ => None,
        }
    }
}

/// A worker's standing on one required item, judged on a given day.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Standing {
    /// Completed and not expiring within 30 days (or never expires).
    Current,
    /// Expires within 30 days, today included.
    ExpiringSoon,
    /// The latest completion has expired.
    Expired,
    /// No completion on record.
    Missing,
}

/// A catalog entry: a training course or a certification.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrainingItem {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub name: String,
    pub kind: ItemKind,
    pub description: Option<String>,
    /// Validity in days after completion. `None` means the completion never expires.
    pub valid_for_days: Option<i32>,
    /// Job roles whose workers must hold this item. Empty means optional for everyone.
    pub required_for_role_ids: Vec<Uuid>,
    pub active: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewTrainingItem {
    pub name: String,
    pub kind: ItemKind,
    #[serde(default, deserialize_with = "trimmed_opt")]
    pub description: Option<String>,
    #[serde(default)]
    pub valid_for_days: Option<i32>,
    #[serde(default)]
    pub required_for_role_ids: Vec<Uuid>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct UpdateTrainingItem {
    pub name: Option<String>,
    pub kind: Option<ItemKind>,
    #[serde(default, deserialize_with = "trimmed_double_opt")]
    pub description: Option<Option<String>>,
    /// Absent keeps the value, `null` clears it (the item never expires).
    #[serde(default, deserialize_with = "crate::serde_util::double_option")]
    pub valid_for_days: Option<Option<i32>>,
    pub required_for_role_ids: Option<Vec<Uuid>>,
    pub active: Option<bool>,
}

/// A completion of an item by a worker. The proof is a document (category `certification`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Record {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub worker_id: Uuid,
    pub item_id: Uuid,
    pub completed_on: NaiveDate,
    pub expires_on: Option<NaiveDate>,
    pub document_id: Option<Uuid>,
    pub certificate_number: Option<String>,
    /// The user who verified the record. `None` until a manager verifies it.
    pub verified_by: Option<Uuid>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewRecord {
    pub item_id: Uuid,
    pub completed_on: NaiveDate,
    /// Overrides the expiry computed from the item's validity period.
    #[serde(default)]
    pub expires_on: Option<NaiveDate>,
    #[serde(default)]
    pub document_id: Option<Uuid>,
    #[serde(default, deserialize_with = "trimmed_opt")]
    pub certificate_number: Option<String>,
}

/// A request for a worker to complete an item by a due date.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Assignment {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub worker_id: Uuid,
    pub item_id: Uuid,
    pub due_on: NaiveDate,
    pub status: AssignmentStatus,
    pub assigned_by: Uuid,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewAssignment {
    pub worker_id: Uuid,
    pub item_id: Uuid,
    pub due_on: NaiveDate,
}

/// One required item and the worker's standing on it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ItemStanding {
    pub item_id: Uuid,
    pub item_name: String,
    pub standing: Standing,
}

/// The self-service view: `GET /me/training`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrainingSummary {
    pub standing: Vec<ItemStanding>,
    pub records: Vec<Record>,
    pub assignments: Vec<Assignment>,
}

/// The expiry date of a completion: the explicit date when given, otherwise `completed_on` plus the
/// item's validity period. `None` when the completion never expires.
pub fn expiry_for(
    completed_on: NaiveDate,
    valid_for_days: Option<i32>,
    explicit: Option<NaiveDate>,
) -> Option<NaiveDate> {
    explicit.or_else(|| {
        valid_for_days.and_then(|d| completed_on.checked_add_signed(Duration::days(i64::from(d))))
    })
}

/// Of several records for the same worker and item, the one that matters today: the one that
/// never expires, otherwise the one with the latest expiry. Ties keep the first.
pub fn current_record(records: &[&Record]) -> Option<Record> {
    let mut best: Option<&Record> = None;
    for r in records {
        best = Some(match best {
            None => r,
            Some(b) => {
                let better = match (r.expires_on, b.expires_on) {
                    (None, _) => r.expires_on.is_none() && b.expires_on.is_some(),
                    (Some(_), None) => false,
                    (Some(a), Some(c)) => a > c,
                };
                if better { r } else { b }
            }
        });
    }
    best.cloned()
}

/// Standing of one completion on `today`. A record that never expires is `Current`.
pub fn standing_of(expires_on: Option<NaiveDate>, today: NaiveDate) -> Standing {
    match expires_on {
        None => Standing::Current,
        Some(e) => {
            let days_left = (e - today).num_days();
            if days_left < 0 {
                Standing::Expired
            } else if days_left <= EXPIRING_SOON_DAYS {
                Standing::ExpiringSoon
            } else {
                Standing::Current
            }
        }
    }
}

/// True when the item is required for a worker holding the given job roles.
pub fn is_required(item: &TrainingItem, role_ids: &[Uuid]) -> bool {
    item.active
        && item
            .required_for_role_ids
            .iter()
            .any(|r| role_ids.contains(r))
}

/// For each required item (active, and required for one of `role_ids`), the worker's standing on
/// `today` from their records. Items come back in the order given.
pub fn standing(
    items: &[TrainingItem],
    records: &[Record],
    role_ids: &[Uuid],
    today: NaiveDate,
) -> Vec<(Uuid, Standing)> {
    items
        .iter()
        .filter(|item| is_required(item, role_ids))
        .map(|item| {
            let mine: Vec<&Record> = records.iter().filter(|r| r.item_id == item.id).collect();
            let s = match current_record(&mine) {
                None => Standing::Missing,
                Some(r) => standing_of(r.expires_on, today),
            };
            (item.id, s)
        })
        .collect()
}

/// Reminder thresholds (from `REMINDER_DAYS`) that a record expiring on `expires_on` has reached
/// by `today`. Expired records and records further than the largest threshold away give nothing.
/// The caller records which thresholds were sent, so each is sent once.
pub fn reminders_due(expires_on: NaiveDate, today: NaiveDate) -> Vec<i64> {
    let days_left = (expires_on - today).num_days();
    if days_left < 0 {
        return Vec::new();
    }
    REMINDER_DAYS
        .iter()
        .copied()
        .filter(|t| days_left <= *t)
        .collect()
}

fn validate_optional_days(v: &mut Validator, field: &str, days: Option<i32>) {
    if let Some(d) = days {
        v.check(
            (1..=36_500).contains(&d),
            field,
            "must be between 1 and 36500 days",
        );
    }
}

pub fn validate_new_item(input: &NewTrainingItem) -> Result<()> {
    let mut v = Validator::new();
    v.required("name", &input.name, 200);
    v.optional("description", input.description.as_deref(), 2000);
    validate_optional_days(&mut v, "valid_for_days", input.valid_for_days);
    v.check(
        input.required_for_role_ids.len() <= 100,
        "required_for_role_ids",
        "must list at most 100 roles",
    );
    v.finish()
}

pub fn validate_update_item(input: &UpdateTrainingItem) -> Result<()> {
    let mut v = Validator::new();
    if let Some(name) = &input.name {
        v.required("name", name, 200);
    }
    if let Some(Some(d)) = &input.description {
        v.optional("description", Some(d.as_str()), 2000);
    }
    if let Some(days) = input.valid_for_days {
        validate_optional_days(&mut v, "valid_for_days", days);
    }
    if let Some(ids) = &input.required_for_role_ids {
        v.check(
            ids.len() <= 100,
            "required_for_role_ids",
            "must list at most 100 roles",
        );
    }
    v.finish()
}

pub fn validate_new_record(input: &NewRecord) -> Result<()> {
    let mut v = Validator::new();
    v.date("completed_on", input.completed_on);
    if let Some(e) = input.expires_on {
        v.date("expires_on", e);
        v.check(
            e >= input.completed_on,
            "expires_on",
            "must be on or after completed_on",
        );
    }
    v.optional(
        "certificate_number",
        input.certificate_number.as_deref(),
        100,
    );
    v.finish()
}

pub fn validate_new_assignment(input: &NewAssignment) -> Result<()> {
    let mut v = Validator::new();
    v.date("due_on", input.due_on);
    v.finish()
}

/// `within_days` for the expiring list: 0 to 3650.
pub fn validate_within_days(days: i64) -> Result<()> {
    let mut v = Validator::new();
    v.check(
        (0..=MAX_WITHIN_DAYS).contains(&days),
        "within_days",
        "must be between 0 and 3650",
    );
    v.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Error;
    use crate::ids::new_id;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    fn item(id: Uuid, roles: Vec<Uuid>, active: bool) -> TrainingItem {
        TrainingItem {
            id,
            organization_id: Uuid::nil(),
            name: "Forklift".into(),
            kind: ItemKind::Certification,
            description: None,
            valid_for_days: Some(365),
            required_for_role_ids: roles,
            active,
            created_at: Utc::now(),
            updated_at: Utc::now(),
        }
    }

    fn record(item_id: Uuid, expires_on: Option<NaiveDate>) -> Record {
        Record {
            id: new_id(),
            organization_id: Uuid::nil(),
            worker_id: Uuid::nil(),
            item_id,
            completed_on: d(2025, 1, 1),
            expires_on,
            document_id: None,
            certificate_number: None,
            verified_by: None,
            created_at: Utc::now(),
        }
    }

    #[test]
    fn expiry_uses_explicit_date_then_validity_then_never() {
        let done = d(2026, 1, 1);
        assert_eq!(expiry_for(done, Some(30), None), Some(d(2026, 1, 31)));
        assert_eq!(
            expiry_for(done, Some(30), Some(d(2027, 6, 1))),
            Some(d(2027, 6, 1))
        );
        assert_eq!(expiry_for(done, None, None), None);
    }

    #[test]
    fn standing_table() {
        let today = d(2026, 6, 1);
        let role = new_id();
        let other_role = new_id();
        let required = item(new_id(), vec![role], true);
        let inactive = item(new_id(), vec![role], false);
        let not_for_role = item(new_id(), vec![other_role], true);
        let optional = item(new_id(), vec![], true);
        let items = [required.clone(), inactive, not_for_role, optional];

        // Missing: required but no record.
        let out = standing(&items, &[], &[role], today);
        assert_eq!(out, vec![(required.id, Standing::Missing)]);

        // Current, expiring at exactly 30 days (boundary), expired.
        let cases = [
            (Some(d(2027, 1, 1)), Standing::Current),
            (Some(today + Duration::days(30)), Standing::ExpiringSoon),
            (Some(today + Duration::days(31)), Standing::Current),
            (Some(today), Standing::ExpiringSoon),
            (Some(today - Duration::days(1)), Standing::Expired),
            (None, Standing::Current),
        ];
        for (expires, want) in cases {
            let recs = [record(required.id, expires)];
            let out = standing(&items, &recs, &[role], today);
            assert_eq!(out, vec![(required.id, want)], "expires {expires:?}");
        }
    }

    #[test]
    fn latest_completion_decides_standing() {
        let today = d(2026, 6, 1);
        let role = new_id();
        let req = item(new_id(), vec![role], true);
        // An old expired record and a renewal that is current: current wins.
        let recs = [
            record(req.id, Some(d(2025, 1, 1))),
            record(req.id, Some(d(2027, 1, 1))),
        ];
        assert_eq!(
            standing(std::slice::from_ref(&req), &recs, &[role], today),
            vec![(req.id, Standing::Current)]
        );
        // A never-expiring record beats any dated one.
        let recs = [record(req.id, Some(d(2026, 6, 2))), record(req.id, None)];
        assert_eq!(
            standing(std::slice::from_ref(&req), &recs, &[role], today),
            vec![(req.id, Standing::Current)]
        );
    }

    #[test]
    fn records_for_other_items_do_not_count() {
        let today = d(2026, 6, 1);
        let role = new_id();
        let req = item(new_id(), vec![role], true);
        let recs = [record(new_id(), None)];
        assert_eq!(
            standing(std::slice::from_ref(&req), &recs, &[role], today),
            vec![(req.id, Standing::Missing)]
        );
    }

    #[test]
    fn reminders_fire_at_thresholds() {
        let today = d(2026, 6, 1);
        assert_eq!(
            reminders_due(today + Duration::days(45), today),
            Vec::<i64>::new()
        );
        assert_eq!(reminders_due(today + Duration::days(30), today), vec![30]);
        assert_eq!(reminders_due(today + Duration::days(7), today), vec![30, 7]);
        assert_eq!(reminders_due(today, today), vec![30, 7]);
        assert_eq!(
            reminders_due(today - Duration::days(1), today),
            Vec::<i64>::new()
        );
    }

    #[test]
    fn unknown_fields_are_rejected() {
        use serde_json::json;
        let base = json!({"name": "Forklift", "kind": "certification"});
        assert!(serde_json::from_value::<NewTrainingItem>(base.clone()).is_ok());
        let mut extra = base;
        extra["salary"] = json!(1);
        assert!(serde_json::from_value::<NewTrainingItem>(extra).is_err());
        assert!(serde_json::from_value::<UpdateTrainingItem>(json!({"salary": 1})).is_err());
        assert!(
            serde_json::from_value::<NewRecord>(json!({
                "item_id": Uuid::nil(), "completed_on": "2026-01-01", "status": "x"
            }))
            .is_err()
        );
        assert!(
            serde_json::from_value::<NewAssignment>(json!({
                "worker_id": Uuid::nil(), "item_id": Uuid::nil(), "due_on": "2026-01-01", "x": 1
            }))
            .is_err()
        );
    }

    #[test]
    fn update_valid_for_days_null_clears_and_absent_keeps() {
        let clear: UpdateTrainingItem =
            serde_json::from_str(r#"{"valid_for_days": null}"#).unwrap();
        assert_eq!(clear.valid_for_days, Some(None));
        let keep: UpdateTrainingItem = serde_json::from_str("{}").unwrap();
        assert_eq!(keep.valid_for_days, None);
    }

    #[test]
    fn item_validation_lists_fields() {
        let bad = NewTrainingItem {
            name: " ".into(),
            kind: ItemKind::Training,
            description: None,
            valid_for_days: Some(0),
            required_for_role_ids: vec![],
        };
        let Err(Error::Validation(errs)) = validate_new_item(&bad) else {
            panic!("expected validation error")
        };
        let fields: Vec<_> = errs.iter().map(|e| e.field.as_str()).collect();
        assert_eq!(fields, ["name", "valid_for_days"]);
    }

    #[test]
    fn record_expiry_must_not_precede_completion() {
        let r = NewRecord {
            item_id: Uuid::nil(),
            completed_on: d(2026, 5, 1),
            expires_on: Some(d(2026, 4, 1)),
            document_id: None,
            certificate_number: None,
        };
        let Err(Error::Validation(errs)) = validate_new_record(&r) else {
            panic!("expected validation error")
        };
        assert_eq!(errs[0].field, "expires_on");
        let ok = NewRecord {
            expires_on: Some(d(2026, 5, 1)),
            ..r
        };
        assert!(validate_new_record(&ok).is_ok());
    }

    #[test]
    fn within_days_bounds() {
        assert!(validate_within_days(0).is_ok());
        assert!(validate_within_days(3650).is_ok());
        assert!(validate_within_days(-1).is_err());
        assert!(validate_within_days(3651).is_err());
    }
}
