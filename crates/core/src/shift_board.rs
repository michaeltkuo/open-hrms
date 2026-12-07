//! Shift board: claims, requests, drops, swaps and contractor gig offers (WP-303, SCH-3..7).
//!
//! Pure types, input shapes and rules. Qualification, slot and permission checks live in the store.
//! See docs/engineering/v0.3-v0.5-design.md (module `shift_board`).
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::Result;
use crate::agreements::PayLine;
use crate::scheduling::{FillMethod, MyShift, Shift};
use crate::validate::Validator;

/// A shift that starts sooner than this many minutes from now cannot be dropped.
pub const DROP_CUTOFF_MINUTES: i64 = 120;
/// Most contractors one offer call may name.
pub const MAX_OFFER_WORKERS: usize = 100;

/// Lifecycle of a request for a `request`-fill shift.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequestStatus {
    Pending,
    Approved,
    Declined,
    Withdrawn,
}

impl RequestStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            RequestStatus::Pending => "pending",
            RequestStatus::Approved => "approved",
            RequestStatus::Declined => "declined",
            RequestStatus::Withdrawn => "withdrawn",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "pending" => RequestStatus::Pending,
            "approved" => RequestStatus::Approved,
            "declined" => RequestStatus::Declined,
            "withdrawn" => RequestStatus::Withdrawn,
            _ => return None,
        })
    }
}

/// Lifecycle of a worker's offer to give up a shift.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DropStatus {
    Open,
    Taken,
    Cancelled,
}

impl DropStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            DropStatus::Open => "open",
            DropStatus::Taken => "taken",
            DropStatus::Cancelled => "cancelled",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "open" => DropStatus::Open,
            "taken" => DropStatus::Taken,
            "cancelled" => DropStatus::Cancelled,
            _ => return None,
        })
    }
}

/// Lifecycle of a swap between two workers' shifts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwapStatus {
    /// Waiting for the target worker to accept.
    Proposed,
    /// Accepted by the target worker; waiting for a manager's approval.
    Accepted,
    /// Approved by a manager and the assignments exchanged.
    Completed,
    Cancelled,
}

impl SwapStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            SwapStatus::Proposed => "proposed",
            SwapStatus::Accepted => "accepted",
            SwapStatus::Completed => "completed",
            SwapStatus::Cancelled => "cancelled",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "proposed" => SwapStatus::Proposed,
            "accepted" => SwapStatus::Accepted,
            "completed" => SwapStatus::Completed,
            "cancelled" => SwapStatus::Cancelled,
            _ => return None,
        })
    }
}

/// What a worker does with a shift on the board.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BoardAction {
    /// Take an open slot now (`claim` shifts).
    Claim,
    /// Ask a manager for a slot (`request` shifts).
    Request,
    /// Take a dropped shift (open drop).
    Take,
}

/// A worker's request for a slot on a `request`-fill shift.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShiftRequest {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub shift_id: Uuid,
    pub worker_id: Uuid,
    pub status: RequestStatus,
    pub decided_by: Option<Uuid>,
    pub decided_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// A worker's offer to give up an assigned shift. The worker stays assigned until someone takes it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShiftDrop {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub shift_id: Uuid,
    pub worker_id: Uuid,
    pub status: DropStatus,
    pub taken_by_worker_id: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// An exchange of two assigned shifts between two workers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShiftSwap {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub requester_shift_id: Uuid,
    pub requester_worker_id: Uuid,
    pub target_shift_id: Uuid,
    pub target_worker_id: Uuid,
    pub status: SwapStatus,
    pub decided_by: Option<Uuid>,
    pub completed_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// One entry on `GET /me/board`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BoardItem {
    #[serde(flatten)]
    pub shift: Shift,
    pub role_name: String,
    pub location_name: String,
    /// IANA time zone of the shift's location.
    pub location_time_zone: String,
    /// Null when the shift has no event.
    pub event_name: Option<String>,
    pub action: BoardAction,
    /// Slots open for this worker to take. For a dropped shift, the dropper's slot counts as open.
    pub open_slots: i32,
    /// Set for dropped shifts (`action` is `take`): the drop to take.
    pub drop_id: Option<Uuid>,
}

/// One entry on `GET /me/offers`: a published, future shift the worker has been offered (contractor gig),
/// plus the assignment to accept or decline.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MyOffer {
    #[serde(flatten)]
    pub shift: MyShift,
    pub assignment_id: Uuid,
}

/// One entry on `GET /me/swap-candidates`: a shift another worker holds that the caller could swap with.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SwapCandidate {
    #[serde(flatten)]
    pub shift: MyShift,
    /// The worker holding the shift.
    pub worker_id: Uuid,
    /// Preferred name if set, otherwise the legal first name. Nothing else about the worker.
    pub worker_first_name: String,
}

/// Query for `GET /shift-drops`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShiftDropFilter {
    pub status: Option<DropStatus>,
}

/// Body of `POST /shift-swaps`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShiftSwapInput {
    /// The requester's own assigned shift.
    pub my_shift_id: Uuid,
    /// The other worker's assigned shift.
    pub their_shift_id: Uuid,
}

/// Body of `POST /shifts/{id}/offer`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OfferInput {
    pub worker_ids: Vec<Uuid>,
}

/// Query for `GET /shift-requests`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShiftRequestFilter {
    pub status: Option<RequestStatus>,
}

/// Query for `GET /shift-swaps`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShiftSwapFilter {
    pub status: Option<SwapStatus>,
}

/// The board action a fill method offers, if any. `assign` shifts are not on the board.
pub fn board_action(fill: FillMethod) -> Option<BoardAction> {
    match fill {
        FillMethod::Claim => Some(BoardAction::Claim),
        FillMethod::Request => Some(BoardAction::Request),
        FillMethod::Assign => None,
    }
}

/// A shift can be dropped only while it starts at least `DROP_CUTOFF_MINUTES` after `now`.
pub fn drop_allowed(starts_at: DateTime<Utc>, now: DateTime<Utc>) -> bool {
    starts_at - now >= Duration::minutes(DROP_CUTOFF_MINUTES)
}

/// A worker is qualified for a role when the agreement in force has a line for that role or a default line.
pub fn covers_role(lines: &[PayLine], role_id: Uuid) -> bool {
    lines
        .iter()
        .any(|l| l.role_id.is_none() || l.role_id == Some(role_id))
}

/// A swap names two different shifts.
pub fn validate_swap_input(input: &ShiftSwapInput) -> Result<()> {
    let mut v = Validator::new();
    v.check(
        input.my_shift_id != input.their_shift_id,
        "their_shift_id",
        "must be a different shift from my_shift_id",
    );
    v.finish()
}

/// An offer names at least one and at most `MAX_OFFER_WORKERS` workers.
pub fn validate_offer_input(input: &OfferInput) -> Result<()> {
    let mut v = Validator::new();
    v.check(
        !input.worker_ids.is_empty(),
        "worker_ids",
        "must name at least one worker",
    );
    v.check(
        input.worker_ids.len() <= MAX_OFFER_WORKERS,
        "worker_ids",
        "must name at most 100 workers",
    );
    v.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Error;
    use crate::agreements::PayBasis;
    use crate::money::Cents;
    use chrono::TimeZone;

    fn line(role: Option<Uuid>) -> PayLine {
        PayLine {
            id: Uuid::nil(),
            role_id: role,
            basis: PayBasis::Hourly,
            amount: Cents(2000),
            unit_label: None,
            commission_bps: None,
            commission_base: None,
            draw: None,
            overtime_eligible: false,
            description: None,
            position: 0,
        }
    }

    fn fields(r: Result<()>) -> Vec<String> {
        match r {
            Err(Error::Validation(e)) => e.into_iter().map(|f| f.field).collect(),
            Err(e) => panic!("unexpected {e:?}"),
            Ok(()) => Vec::new(),
        }
    }

    #[test]
    fn enums_round_trip() {
        for s in ["pending", "approved", "declined", "withdrawn"] {
            assert_eq!(RequestStatus::parse(s).unwrap().as_str(), s);
        }
        for s in ["open", "taken", "cancelled"] {
            assert_eq!(DropStatus::parse(s).unwrap().as_str(), s);
        }
        for s in ["proposed", "accepted", "completed", "cancelled"] {
            assert_eq!(SwapStatus::parse(s).unwrap().as_str(), s);
        }
        assert!(SwapStatus::parse("approved").is_none());
    }

    #[test]
    fn board_action_by_fill_method() {
        assert_eq!(board_action(FillMethod::Claim), Some(BoardAction::Claim));
        assert_eq!(
            board_action(FillMethod::Request),
            Some(BoardAction::Request)
        );
        assert_eq!(board_action(FillMethod::Assign), None);
    }

    #[test]
    fn drop_cutoff_is_two_hours() {
        let now = Utc.with_ymd_and_hms(2030, 3, 10, 12, 0, 0).unwrap();
        let at = |mins: i64| now + Duration::minutes(mins);
        assert!(drop_allowed(at(120), now)); // exactly 2 h
        assert!(drop_allowed(at(24 * 60), now));
        assert!(!drop_allowed(at(119), now));
        assert!(!drop_allowed(at(0), now));
        assert!(!drop_allowed(at(-30), now));
    }

    #[test]
    fn qualified_by_role_line_or_default_line() {
        let server = Uuid::from_u128(1);
        let bartender = Uuid::from_u128(2);
        assert!(!covers_role(&[], server));
        assert!(covers_role(&[line(None)], server));
        assert!(covers_role(&[line(Some(server))], server));
        assert!(!covers_role(&[line(Some(bartender))], server));
        assert!(covers_role(&[line(Some(bartender)), line(None)], server));
    }

    #[test]
    fn swap_needs_two_different_shifts() {
        let a = Uuid::from_u128(10);
        let b = Uuid::from_u128(11);
        assert!(
            fields(validate_swap_input(&ShiftSwapInput {
                my_shift_id: a,
                their_shift_id: b
            }))
            .is_empty()
        );
        assert_eq!(
            fields(validate_swap_input(&ShiftSwapInput {
                my_shift_id: a,
                their_shift_id: a
            })),
            ["their_shift_id"]
        );
    }

    #[test]
    fn offer_needs_between_one_and_max_workers() {
        let input = |n: usize| OfferInput {
            worker_ids: vec![Uuid::nil(); n],
        };
        assert_eq!(fields(validate_offer_input(&input(0))), ["worker_ids"]);
        assert!(fields(validate_offer_input(&input(1))).is_empty());
        assert!(fields(validate_offer_input(&input(MAX_OFFER_WORKERS))).is_empty());
        assert_eq!(
            fields(validate_offer_input(&input(MAX_OFFER_WORKERS + 1))),
            ["worker_ids"]
        );
    }
}
