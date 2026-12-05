//! The audit log (PRD PLT-3). Call `record` inside the same transaction as the change.
use chrono::{DateTime, Utc};
use hrms_core::Result;
use hrms_core::auth::{Actor, Permission};
use hrms_core::ids::new_id;
use serde::Serialize;
use uuid::Uuid;

use crate::Store;
use crate::db::{Tx, db_err, now};

/// Writes one audit entry. `before` / `after` are serialized to JSON; pass `None::<&()>` when absent.
pub async fn record<B: Serialize, A: Serialize>(
    tx: &mut Tx,
    actor: &Actor,
    action: &str,
    entity_type: &str,
    entity_id: Uuid,
    before: Option<&B>,
    after: Option<&A>,
) -> Result<()> {
    let before = before.map(|b| serde_json::to_string(b).unwrap_or_default());
    let after = after.map(|a| serde_json::to_string(a).unwrap_or_default());
    sqlx::query(
        "INSERT INTO audit_log (id, organization_id, actor_user_id, actor_type, action, entity_type, entity_id, before_json, after_json, at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(new_id())
    .bind(actor.organization_id)
    .bind(actor.user_id)
    .bind(actor.actor_type.as_str())
    .bind(action)
    .bind(entity_type)
    .bind(entity_id)
    .bind(before)
    .bind(after)
    .bind(now())
    .execute(&mut **tx)
    .await
    .map_err(db_err)?;
    Ok(())
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct AuditEntry {
    pub id: Uuid,
    pub actor_user_id: Uuid,
    pub actor_type: String,
    pub action: String,
    pub entity_type: String,
    pub entity_id: Uuid,
    pub before_json: Option<String>,
    pub after_json: Option<String>,
    pub at: DateTime<Utc>,
}

#[derive(Debug, Clone, Default, serde::Deserialize)]
pub struct AuditQuery {
    pub entity_type: Option<String>,
    pub entity_id: Option<Uuid>,
    pub limit: Option<i64>,
}

/// Newest first.
pub async fn list(store: &Store, actor: &Actor, q: &AuditQuery) -> Result<Vec<AuditEntry>> {
    actor.require(Permission::AuditRead)?;
    sqlx::query_as::<_, AuditEntry>(
        "SELECT id, actor_user_id, actor_type, action, entity_type, entity_id, before_json, after_json, at
         FROM audit_log
         WHERE organization_id = ?
           AND (? IS NULL OR entity_type = ?)
           AND (? IS NULL OR entity_id = ?)
         ORDER BY at DESC, id DESC
         LIMIT ?",
    )
    .bind(actor.organization_id)
    .bind(&q.entity_type)
    .bind(&q.entity_type)
    .bind(q.entity_id)
    .bind(q.entity_id)
    .bind(q.limit.unwrap_or(100).clamp(1, 1000))
    .fetch_all(&store.pool)
    .await
    .map_err(db_err)
}
