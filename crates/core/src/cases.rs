//! HR cases (WP-503, CASE-1..3): confidential case files for complaints, investigations,
//! accommodations and workplace injuries. This module holds the types, the input rules and the
//! visibility rule. Storage and audit live in `hrms_store::cases`.
//!
//! Who may see a case is decided by `case_visible`: HR (owner, HR admin) sees every case, an
//! investigator sees the cases they are assigned to, and nobody sees a case in which they are a
//! subject. Entries are append-only: there is no update or delete input for them.
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::Result;
use crate::auth::{AccessRole, Actor, Permission};
use crate::serde_util::trimmed_opt;
use crate::validate::Validator;

/// What kind of matter the case is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaseType {
    Complaint,
    HarassmentDiscrimination,
    Investigation,
    Accommodation,
    WorkplaceInjury,
    Other,
}

impl CaseType {
    pub fn as_str(self) -> &'static str {
        match self {
            CaseType::Complaint => "complaint",
            CaseType::HarassmentDiscrimination => "harassment_discrimination",
            CaseType::Investigation => "investigation",
            CaseType::Accommodation => "accommodation",
            CaseType::WorkplaceInjury => "workplace_injury",
            CaseType::Other => "other",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "complaint" => CaseType::Complaint,
            "harassment_discrimination" => CaseType::HarassmentDiscrimination,
            "investigation" => CaseType::Investigation,
            "accommodation" => CaseType::Accommodation,
            "workplace_injury" => CaseType::WorkplaceInjury,
            "other" => CaseType::Other,
            _ => return None,
        })
    }
}

/// Where a case stands. `Closed` requires an outcome (see `validate_closing`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaseStatus {
    Open,
    Investigating,
    Resolved,
    Closed,
}

impl CaseStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            CaseStatus::Open => "open",
            CaseStatus::Investigating => "investigating",
            CaseStatus::Resolved => "resolved",
            CaseStatus::Closed => "closed",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "open" => CaseStatus::Open,
            "investigating" => CaseStatus::Investigating,
            "resolved" => CaseStatus::Resolved,
            "closed" => CaseStatus::Closed,
            _ => return None,
        })
    }
}

/// A person connected to a case. Subjects never see the case.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PartyRole {
    Reporter,
    Subject,
    Witness,
    Affected,
}

impl PartyRole {
    pub fn as_str(self) -> &'static str {
        match self {
            PartyRole::Reporter => "reporter",
            PartyRole::Subject => "subject",
            PartyRole::Witness => "witness",
            PartyRole::Affected => "affected",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "reporter" => PartyRole::Reporter,
            "subject" => PartyRole::Subject,
            "witness" => PartyRole::Witness,
            "affected" => PartyRole::Affected,
            _ => return None,
        })
    }
}

/// How the case reached HR: `hr`, `manager`, `self` (self-service) or `other`.
pub const INTAKE_CHANNELS: &[&str] = &["hr", "manager", "self", "other"];

/// Entry kinds a person may write. `status_change` and `outcome` entries are written by the
/// system when a case's status or outcome changes.
pub const USER_ENTRY_KINDS: &[&str] = &["note", "interview", "evidence"];

/// Every entry kind stored in the database.
pub const ENTRY_KINDS: &[&str] = &["note", "interview", "evidence", "status_change", "outcome"];

/// A case file. `number` is "CASE-2026-0001", unique per organization per year.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Case {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub number: String,
    pub case_type: CaseType,
    pub status: CaseStatus,
    pub title: String,
    pub summary: String,
    pub intake_by: Uuid,
    pub intake_channel: String,
    pub opened_on: NaiveDate,
    pub assigned_user_ids: Vec<Uuid>,
    pub outcome: Option<String>,
    pub closed_on: Option<NaiveDate>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// A person named on a case: a worker, or someone outside the worker records (`name`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CaseParty {
    pub case_id: Uuid,
    pub worker_id: Option<Uuid>,
    pub name: Option<String>,
    pub role: PartyRole,
}

/// One line in a case's append-only log.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CaseEntry {
    pub id: Uuid,
    pub case_id: Uuid,
    pub author_user_id: Uuid,
    pub kind: String,
    pub body: String,
    pub document_id: Option<Uuid>,
    pub at: DateTime<Utc>,
}

/// What a reporter sees about a case they reported: status, never entries or outcome.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MyCase {
    pub id: Uuid,
    pub number: String,
    pub case_type: CaseType,
    pub status: CaseStatus,
    pub title: String,
    pub opened_on: NaiveDate,
    pub closed_on: Option<NaiveDate>,
    pub updated_at: DateTime<Utc>,
}

/// Opens a case (HR side).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewCase {
    pub case_type: CaseType,
    pub title: String,
    pub summary: String,
    pub intake_channel: String,
    #[serde(default)]
    pub opened_on: Option<NaiveDate>,
    #[serde(default)]
    pub assigned_user_ids: Vec<Uuid>,
}

/// Self-service intake: a worker reports a matter about themselves or others.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewSelfCase {
    pub case_type: CaseType,
    pub title: String,
    pub summary: String,
}

/// Changes a case. Every field is optional; absent means unchanged.
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct UpdateCase {
    pub status: Option<CaseStatus>,
    pub assigned_user_ids: Option<Vec<Uuid>>,
    pub outcome: Option<String>,
}

/// Adds a party. Exactly one of `worker_id` (a worker) or `name` (someone else) is given.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewCaseParty {
    #[serde(default)]
    pub worker_id: Option<Uuid>,
    #[serde(default, deserialize_with = "trimmed_opt")]
    pub name: Option<String>,
    pub role: PartyRole,
}

/// Appends an entry. `evidence` entries must name a confidential `other` document.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewCaseEntry {
    pub kind: String,
    pub body: String,
    #[serde(default)]
    pub document_id: Option<Uuid>,
}

/// "CASE-2026-0001".
pub fn format_case_number(year: i32, seq: u32) -> String {
    format!("CASE-{year}-{seq:04}")
}

/// The sequence part of a case number for `year`, or None when the number is for another year
/// or is malformed.
pub fn parse_case_seq(number: &str, year: i32) -> Option<u32> {
    let rest = number.strip_prefix(format!("CASE-{year}-").as_str())?;
    if rest.len() < 4 || !rest.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    rest.parse().ok()
}

/// Rules for opening a case. `today` bounds `opened_on`.
pub fn validate_new_case(input: &NewCase, today: NaiveDate) -> Result<()> {
    let mut v = Validator::new();
    v.required("title", &input.title, 200);
    v.required("summary", &input.summary, 5000);
    v.check(
        INTAKE_CHANNELS.contains(&input.intake_channel.as_str()),
        "intake_channel",
        "must be one of hr, manager, self, other",
    );
    if let Some(d) = input.opened_on {
        v.date("opened_on", d);
        v.check(d <= today, "opened_on", "cannot be in the future");
    }
    v.finish()
}

/// Rules for a self-service report.
pub fn validate_new_self_case(input: &NewSelfCase) -> Result<()> {
    let mut v = Validator::new();
    v.required("title", &input.title, 200);
    v.required("summary", &input.summary, 5000);
    v.finish()
}

/// Field rules for a change. Whether the result may be closed is checked by `validate_closing`.
pub fn validate_update_case(input: &UpdateCase) -> Result<()> {
    let mut v = Validator::new();
    if let Some(outcome) = &input.outcome {
        v.required("outcome", outcome, 5000);
    }
    v.finish()
}

/// A closed case must have an outcome. Call with the status and outcome the case will have.
pub fn validate_closing(status: CaseStatus, outcome: Option<&str>) -> Result<()> {
    let mut v = Validator::new();
    if status == CaseStatus::Closed {
        v.check(
            outcome.is_some_and(|o| !o.trim().is_empty()),
            "outcome",
            "is required to close a case",
        );
    }
    v.finish()
}

/// A party is a worker or a named outsider, never both and never neither.
pub fn validate_new_party(input: &NewCaseParty) -> Result<()> {
    let mut v = Validator::new();
    match (input.worker_id, input.name.as_deref()) {
        (Some(_), Some(_)) => v.error("name", "must be empty when a worker is linked"),
        (None, None) => v.error("worker_id", "is required unless name is given"),
        (None, Some(name)) => v.required("name", name, 200),
        (Some(_), None) => {}
    }
    v.finish()
}

/// Entries by people are notes, interview notes or evidence. Evidence names a document, and
/// only evidence does.
pub fn validate_new_entry(input: &NewCaseEntry) -> Result<()> {
    let mut v = Validator::new();
    v.check(
        USER_ENTRY_KINDS.contains(&input.kind.as_str()),
        "kind",
        "must be note, interview or evidence",
    );
    v.required("body", &input.body, 10_000);
    if input.kind == "evidence" {
        v.check(
            input.document_id.is_some(),
            "document_id",
            "is required for evidence",
        );
    } else {
        v.check(
            input.document_id.is_none(),
            "document_id",
            "is only allowed for evidence",
        );
    }
    v.finish()
}

/// Whether the roles hold `CasesAccess`, so they may be assigned to a case.
pub fn can_hold_case(roles: &[AccessRole]) -> bool {
    Permission::CasesAccess
        .granted_to()
        .iter()
        .any(|r| roles.contains(r))
}

/// The visibility rule (CASE-3). `subject_worker_ids` are the worker ids of the case's subjects.
/// HR (owner, HR admin) sees every case. Others see a case only when assigned to it. A subject
/// never sees the case, whatever their roles. The caller still checks `CasesAccess` first.
pub fn case_visible(
    actor: &Actor,
    assigned_user_ids: &[Uuid],
    subject_worker_ids: &[Uuid],
) -> bool {
    if actor
        .worker_id
        .is_some_and(|w| subject_worker_ids.contains(&w))
    {
        return false;
    }
    let hr = actor
        .roles
        .iter()
        .any(|r| matches!(r, AccessRole::Owner | AccessRole::HrAdmin));
    hr || assigned_user_ids.contains(&actor.user_id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Error;
    use crate::auth::ActorType;
    use serde_json::json;

    fn day(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    fn fields(r: Result<()>) -> Vec<String> {
        let Err(Error::Validation(errs)) = r else {
            panic!("expected validation error, got {r:?}")
        };
        errs.into_iter().map(|e| e.field).collect()
    }

    fn actor(roles: &[AccessRole], user: Uuid, worker: Option<Uuid>) -> Actor {
        Actor {
            user_id: user,
            organization_id: Uuid::nil(),
            actor_type: ActorType::User,
            roles: roles.to_vec(),
            worker_id: worker,
        }
    }

    #[test]
    fn case_numbers_format_and_parse() {
        assert_eq!(format_case_number(2026, 1), "CASE-2026-0001");
        assert_eq!(format_case_number(2026, 12345), "CASE-2026-12345");
        let table = [
            ("CASE-2026-0007", 2026, Some(7)),
            ("CASE-2026-12345", 2026, Some(12345)),
            ("CASE-2027-0001", 2026, None),
            ("CASE-2026-07", 2026, None),
            ("CASE-2026-00a1", 2026, None),
            ("case-2026-0001", 2026, None),
        ];
        for (number, year, want) in table {
            assert_eq!(parse_case_seq(number, year), want, "{number}");
        }
    }

    #[test]
    fn enums_round_trip_and_serde_names_match() {
        for t in [
            CaseType::Complaint,
            CaseType::HarassmentDiscrimination,
            CaseType::Investigation,
            CaseType::Accommodation,
            CaseType::WorkplaceInjury,
            CaseType::Other,
        ] {
            assert_eq!(CaseType::parse(t.as_str()), Some(t));
            assert_eq!(serde_json::to_value(t).unwrap(), json!(t.as_str()), "{t:?}");
        }
        for s in [
            CaseStatus::Open,
            CaseStatus::Investigating,
            CaseStatus::Resolved,
            CaseStatus::Closed,
        ] {
            assert_eq!(CaseStatus::parse(s.as_str()), Some(s));
            assert_eq!(serde_json::to_value(s).unwrap(), json!(s.as_str()));
        }
        for p in [
            PartyRole::Reporter,
            PartyRole::Subject,
            PartyRole::Witness,
            PartyRole::Affected,
        ] {
            assert_eq!(PartyRole::parse(p.as_str()), Some(p));
            assert_eq!(serde_json::to_value(p).unwrap(), json!(p.as_str()));
        }
        assert_eq!(CaseType::parse("harassment"), None);
        assert_eq!(CaseStatus::parse("reopened"), None);
    }

    #[test]
    fn new_case_rules() {
        let today = day(2026, 6, 1);
        let ok = NewCase {
            case_type: CaseType::Complaint,
            title: "Break room".into(),
            summary: "Details".into(),
            intake_channel: "hr".into(),
            opened_on: Some(day(2026, 5, 30)),
            assigned_user_ids: vec![],
        };
        assert!(validate_new_case(&ok, today).is_ok());
        assert_eq!(
            fields(validate_new_case(
                &NewCase {
                    intake_channel: "email".into(),
                    ..ok.clone()
                },
                today
            )),
            ["intake_channel"]
        );
        assert_eq!(
            fields(validate_new_case(
                &NewCase {
                    opened_on: Some(day(2026, 6, 2)),
                    ..ok.clone()
                },
                today
            )),
            ["opened_on"]
        );
        assert_eq!(
            fields(validate_new_case(
                &NewCase {
                    title: "  ".into(),
                    summary: "".into(),
                    ..ok
                },
                today
            )),
            ["title", "summary"]
        );
    }

    #[test]
    fn closing_needs_an_outcome() {
        let table = [
            (CaseStatus::Open, None, true),
            (CaseStatus::Resolved, None, true),
            (CaseStatus::Closed, None, false),
            (CaseStatus::Closed, Some("  "), false),
            (CaseStatus::Closed, Some("Warning issued"), true),
        ];
        for (status, outcome, ok) in table {
            assert_eq!(
                validate_closing(status, outcome).is_ok(),
                ok,
                "{status:?} {outcome:?}"
            );
        }
    }

    #[test]
    fn party_is_a_worker_or_a_name() {
        let w = Uuid::nil();
        let table = [
            (Some(w), None, true),
            (None, Some("Jordan Vendor"), true),
            (Some(w), Some("Also named"), false),
            (None, None, false),
            (None, Some("   "), false),
        ];
        for (worker_id, name, ok) in table {
            let p = NewCaseParty {
                worker_id,
                name: name.map(Into::into),
                role: PartyRole::Witness,
            };
            assert_eq!(validate_new_party(&p).is_ok(), ok, "{worker_id:?} {name:?}");
        }
    }

    #[test]
    fn entries_follow_their_kind_rules() {
        let doc = Some(Uuid::nil());
        let table = [
            ("note", "Met the reporter", None, true),
            ("interview", "Spoke to the witness", None, true),
            ("evidence", "Email export", doc, true),
            ("evidence", "Email export", None, false),
            ("note", "Attached", doc, false),
            ("status_change", "Forged", None, false),
            ("outcome", "Forged", None, false),
            ("note", "  ", None, false),
        ];
        for (kind, body, document_id, ok) in table {
            let e = NewCaseEntry {
                kind: kind.into(),
                body: body.into(),
                document_id,
            };
            assert_eq!(validate_new_entry(&e).is_ok(), ok, "{kind} {body:?}");
        }
    }

    #[test]
    fn can_hold_case_matches_cases_access() {
        assert!(can_hold_case(&[AccessRole::Investigator]));
        assert!(can_hold_case(&[AccessRole::HrAdmin]));
        assert!(!can_hold_case(&[AccessRole::Manager]));
        assert!(!can_hold_case(&[AccessRole::Employee]));
    }

    #[test]
    fn visibility_table() {
        let me = Uuid::now_v7();
        let other = Uuid::now_v7();
        let my_worker = Uuid::now_v7();
        let assigned = [me];
        let unassigned = [other];
        let subject_me = [my_worker];
        let no_subjects: [Uuid; 0] = [];
        // (roles, user assigned?, actor worker is subject?, visible?)
        let table: [(&[AccessRole], bool, bool, bool); 8] = [
            (&[AccessRole::Owner], false, false, true),
            (&[AccessRole::HrAdmin], false, false, true),
            (&[AccessRole::Investigator], true, false, true),
            (&[AccessRole::Investigator], false, false, false),
            (&[AccessRole::Investigator], true, true, false),
            (&[AccessRole::HrAdmin], false, true, false),
            (&[AccessRole::Owner], true, true, false),
            (&[AccessRole::Manager], true, false, true),
        ];
        for (roles, is_assigned, is_subject, want) in table {
            let worker = if is_subject { Some(my_worker) } else { None };
            let a = actor(roles, me, worker);
            let assignees: &[Uuid] = if is_assigned { &assigned } else { &unassigned };
            let subjects: &[Uuid] = if is_subject {
                &subject_me
            } else {
                &no_subjects
            };
            assert_eq!(
                case_visible(&a, assignees, subjects),
                want,
                "roles {roles:?} assigned {is_assigned} subject {is_subject}"
            );
        }
    }

    #[test]
    fn inputs_reject_unknown_fields() {
        assert!(
            serde_json::from_value::<NewSelfCase>(json!({
                "case_type": "complaint", "title": "t", "summary": "s"
            }))
            .is_ok()
        );
        assert!(
            serde_json::from_value::<NewSelfCase>(json!({
                "case_type": "complaint", "title": "t", "summary": "s", "status": "closed"
            }))
            .is_err()
        );
        assert!(serde_json::from_value::<UpdateCase>(json!({"outcome": "x"})).is_ok());
        assert!(serde_json::from_value::<UpdateCase>(json!({"salary": 1})).is_err());
        assert!(
            serde_json::from_value::<NewCaseEntry>(json!({
                "kind": "note", "body": "b", "author_user_id": Uuid::nil()
            }))
            .is_err()
        );
        assert!(
            serde_json::from_value::<NewCaseParty>(json!({
                "name": "x", "role": "witness", "case_id": Uuid::nil()
            }))
            .is_err()
        );
    }
}
