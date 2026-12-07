//! Executors for pending agent actions (PLT-8), keyed by kind. WP-208 defines the executor type and the
//! first entry; later WPs add entries. See `docs/engineering/v0.2-design.md`.
use std::future::Future;
use std::pin::Pin;

use hrms_core::Error;
use hrms_core::auth::{Actor, Permission};
use hrms_core::personnel_actions::DecisionInput;
use hrms_store::offers;
use hrms_store::personnel_actions as personnel;
use serde::Deserialize;
use serde_json::Value;
use uuid::Uuid;

use crate::AppState;
use crate::error::{ApiError, ApiResult};

/// Kind of a queued personnel action approval (payload: `{"id": uuid, "decision_note": string|null}`).
pub const PERSONNEL_ACTION_APPROVE: &str = "personnel_action.approve";

/// Kind of a queued offer send (WP-210; payload: `{"id": uuid}`).
pub const OFFER_SEND: &str = "offer.send";

/// Kind of a queued offer void (WP-210; payload: `{"id": uuid, "reason": string}`).
pub const OFFER_VOID: &str = "offer.void";

/// Runs a pending action as the approving person. Gets the app state, that person, and the stored payload;
/// returns the JSON result to record. A boxed future keeps the registry free of extra crates.
pub type Executor =
    fn(AppState, Actor, Value) -> Pin<Box<dyn Future<Output = ApiResult<Value>> + Send>>;

/// The executor for `kind`, or `None` when no executor is registered for it.
pub fn executor(kind: &str) -> Option<Executor> {
    match kind {
        PERSONNEL_ACTION_APPROVE => Some(approve_personnel_action),
        OFFER_SEND => Some(send_offer),
        OFFER_VOID => Some(void_offer),
        _ => None,
    }
}

/// The permission a person needs to approve or reject a pending action of `kind`.
pub fn required_permission(kind: &str) -> Option<Permission> {
    match kind {
        PERSONNEL_ACTION_APPROVE => Some(Permission::PersonnelActionsApprove),
        OFFER_SEND | OFFER_VOID => Some(Permission::OffersWrite),
        _ => None,
    }
}

#[derive(Deserialize)]
struct ApprovePayload {
    id: Uuid,
    decision_note: Option<String>,
}

fn approve_personnel_action(
    s: AppState,
    actor: Actor,
    payload: Value,
) -> Pin<Box<dyn Future<Output = ApiResult<Value>> + Send>> {
    Box::pin(async move {
        let p: ApprovePayload =
            serde_json::from_value(payload).map_err(|e| ApiError(Error::internal(e)))?;
        let today = chrono::Utc::now().date_naive();
        let action = personnel::approve_action(
            &s.store,
            &actor,
            p.id,
            DecisionInput {
                decision_note: p.decision_note,
            },
            today,
        )
        .await?;
        serde_json::to_value(action).map_err(|e| ApiError(Error::internal(e)))
    })
}

#[derive(Deserialize)]
struct OfferIdPayload {
    id: Uuid,
}

#[derive(Deserialize)]
struct VoidOfferPayload {
    id: Uuid,
    reason: String,
}

fn send_offer(
    s: AppState,
    actor: Actor,
    payload: Value,
) -> Pin<Box<dyn Future<Output = ApiResult<Value>> + Send>> {
    Box::pin(async move {
        let p: OfferIdPayload =
            serde_json::from_value(payload).map_err(|e| ApiError(Error::internal(e)))?;
        let offer = offers::send_offer(&s.store, &actor, p.id).await?;
        serde_json::to_value(offer).map_err(|e| ApiError(Error::internal(e)))
    })
}

fn void_offer(
    s: AppState,
    actor: Actor,
    payload: Value,
) -> Pin<Box<dyn Future<Output = ApiResult<Value>> + Send>> {
    Box::pin(async move {
        let p: VoidOfferPayload =
            serde_json::from_value(payload).map_err(|e| ApiError(Error::internal(e)))?;
        let offer = offers::void_offer(&s.store, &actor, p.id, p.reason).await?;
        serde_json::to_value(offer).map_err(|e| ApiError(Error::internal(e)))
    })
}
