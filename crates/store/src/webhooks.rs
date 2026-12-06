//! Webhooks (scaffold: `emit`). WP-309 adds subscriptions, fan-out and signed delivery; keep `emit`'s signature.
use hrms_core::ids::new_id;
use hrms_core::{Error, Result};
use uuid::Uuid;

use crate::db::{Tx, db_err, now};

/// Records an event (e.g. "shift.claimed") in the caller's transaction. Payload: ids and non-sensitive fields only.
pub async fn emit(
    tx: &mut Tx,
    organization_id: Uuid,
    event: &str,
    payload: serde_json::Value,
) -> Result<()> {
    let payload = serde_json::to_string(&payload).map_err(Error::internal)?;
    sqlx::query(
        "INSERT INTO webhook_events (id, organization_id, event, payload, created_at) VALUES (?, ?, ?, ?, ?)",
    )
    .bind(new_id())
    .bind(organization_id)
    .bind(event)
    .bind(payload)
    .bind(now())
    .execute(&mut **tx)
    .await
    .map_err(db_err)?;
    Ok(())
}
