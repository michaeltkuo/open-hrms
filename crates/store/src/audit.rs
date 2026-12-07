//! The audit log (PRD PLT-3). Call `record` inside the same transaction as the change.
use chrono::{DateTime, Utc};
use hrms_core::Result;
use hrms_core::auth::{Actor, Permission};
use hrms_core::ids::new_id;
use serde::Serialize;
use uuid::Uuid;

use crate::Store;
use crate::db::{Page, Tx, db_err, now};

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
}

/// Newest first, the first 100 matching entries. Use `list_page` for paging.
pub async fn list(store: &Store, actor: &Actor, q: &AuditQuery) -> Result<Vec<AuditEntry>> {
    let page = Page {
        limit: 100,
        offset: 0,
    };
    Ok(list_page(store, actor, q, page).await?.0)
}

/// Newest first. Returns one page and the total number of matching entries (before paging).
pub async fn list_page(
    store: &Store,
    actor: &Actor,
    q: &AuditQuery,
    page: Page,
) -> Result<(Vec<AuditEntry>, i64)> {
    actor.require(Permission::AuditRead)?;
    let total: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM audit_log
         WHERE organization_id = ?
           AND (? IS NULL OR entity_type = ?)
           AND (? IS NULL OR entity_id = ?)",
    )
    .bind(actor.organization_id)
    .bind(&q.entity_type)
    .bind(&q.entity_type)
    .bind(q.entity_id)
    .bind(q.entity_id)
    .fetch_one(&store.pool)
    .await
    .map_err(db_err)?;
    let rows = sqlx::query_as::<_, AuditEntry>(
        "SELECT id, actor_user_id, actor_type, action, entity_type, entity_id, before_json, after_json, at
         FROM audit_log
         WHERE organization_id = ?
           AND (? IS NULL OR entity_type = ?)
           AND (? IS NULL OR entity_id = ?)
         ORDER BY at DESC, id DESC
         LIMIT ? OFFSET ?",
    )
    .bind(actor.organization_id)
    .bind(&q.entity_type)
    .bind(&q.entity_type)
    .bind(q.entity_id)
    .bind(q.entity_id)
    .bind(page.limit)
    .bind(page.offset)
    .fetch_all(&store.pool)
    .await
    .map_err(db_err)?;
    Ok((rows, total))
}
