//! Scoped permissions for managers (PRD PLT-2). See `hrms_core::scopes` for the rule.
//!
//! `worker_scope` computes which workers a scoped actor may act on; list services filter
//! with it and write services call `require_in_scope` right after their permission check.
//! Unscoped actors (`worker_scope` = `None`) are never filtered, so existing behavior is
//! unchanged for them.
use std::collections::HashSet;

use chrono::{DateTime, Utc};
use hrms_core::auth::{Actor, Permission};
use hrms_core::ids::new_id;
use hrms_core::scopes::{
    MAX_CHAIN_DEPTH, NewUserScope, ScopeKind, UserScope, is_scoped, outside_scope,
};
use hrms_core::{Error, FieldError, Result};
use sqlx::SqliteConnection;
use uuid::Uuid;

use crate::Store;
use crate::audit;
use crate::db::{db_err, now};
use crate::users::get_user;

#[derive(sqlx::FromRow)]
struct ScopeRow {
    id: Uuid,
    organization_id: Uuid,
    user_id: Uuid,
    kind: String,
    ref_id: Uuid,
    created_at: DateTime<Utc>,
}

impl TryFrom<ScopeRow> for UserScope {
    type Error = Error;

    fn try_from(r: ScopeRow) -> Result<Self> {
        let kind = ScopeKind::parse(&r.kind)
            .ok_or_else(|| Error::internal(format!("unknown scope kind {}", r.kind)))?;
        Ok(UserScope {
            id: r.id,
            organization_id: r.organization_id,
            user_id: r.user_id,
            kind,
            ref_id: r.ref_id,
            created_at: r.created_at,
        })
    }
}

/// `None` = unrestricted (the actor is not scoped). `Some(set)` = the worker ids the actor
/// may act on: everyone who reports to them directly or indirectly (manager chain from their
/// own worker record, depth capped), plus the workers matched by their `user_scopes` rows.
/// A scoped actor with no linked worker and no rows gets `Some(empty)`.
pub async fn worker_scope(
    tx: &mut SqliteConnection,
    actor: &Actor,
) -> Result<Option<HashSet<Uuid>>> {
    if !is_scoped(&actor.roles) {
        return Ok(None);
    }
    let mut ids = HashSet::new();
    if let Some(worker_id) = actor.worker_id {
        let reports: Vec<(Uuid,)> = sqlx::query_as(
            "WITH RECURSIVE chain(id, depth) AS (
                SELECT id, 1 FROM workers WHERE manager_id = ? AND organization_id = ?
                UNION ALL
                SELECT w.id, c.depth + 1 FROM workers w JOIN chain c ON w.manager_id = c.id
                WHERE w.organization_id = ? AND c.depth < ?
             )
             SELECT id FROM chain",
        )
        .bind(worker_id)
        .bind(actor.organization_id)
        .bind(actor.organization_id)
        .bind(MAX_CHAIN_DEPTH)
        .fetch_all(&mut *tx)
        .await
        .map_err(db_err)?;
        ids.extend(reports.into_iter().map(|(id,)| id));
    }
    let matched: Vec<(Uuid,)> = sqlx::query_as(
        "SELECT w.id FROM workers w
         JOIN user_scopes s ON s.organization_id = w.organization_id AND s.user_id = ?
         WHERE w.organization_id = ? AND (
               (s.kind = 'department' AND w.department_id = s.ref_id)
            OR (s.kind = 'work_location' AND w.home_location_id = s.ref_id)
            OR (s.kind = 'legal_employer' AND w.legal_employer_id = s.ref_id))",
    )
    .bind(actor.user_id)
    .bind(actor.organization_id)
    .fetch_all(&mut *tx)
    .await
    .map_err(db_err)?;
    ids.extend(matched.into_iter().map(|(id,)| id));
    Ok(Some(ids))
}

/// Fails with `Forbidden` ("worker is outside your scope") when a scoped actor may not act on
/// `worker_id`. Self-service (`is_self`) and unscoped actors always pass.
pub async fn require_in_scope(
    tx: &mut SqliteConnection,
    actor: &Actor,
    worker_id: Uuid,
) -> Result<()> {
    if actor.is_self(worker_id) {
        return Ok(());
    }
    match worker_scope(tx, actor).await? {
        None => Ok(()),
        Some(set) if set.contains(&worker_id) => Ok(()),
        Some(_) => Err(outside_scope()),
    }
}

/// `worker_scope` plus the actor's own worker record, for list filters: self-service rows are
/// never hidden from the person they describe. `None` stays `None`.
pub fn with_self(scope: Option<HashSet<Uuid>>, actor: &Actor) -> Option<HashSet<Uuid>> {
    scope.map(|mut set| {
        if let Some(worker_id) = actor.worker_id {
            set.insert(worker_id);
        }
        set
    })
}

/// For list filters: whether a row about `worker_id` is visible given a `worker_scope` result.
/// Self is always visible.
pub fn allows(scope: &Option<HashSet<Uuid>>, actor: &Actor, worker_id: Uuid) -> bool {
    if actor.is_self(worker_id) {
        return true;
    }
    match scope {
        None => true,
        Some(set) => set.contains(&worker_id),
    }
}

/// SQL that restricts `column` (a constant column name) to a scope set, for list queries.
/// Returns an empty string when unrestricted, otherwise ` AND column IN (?, ?, ...)` and the
/// ids to bind, in order, at that point of the query. An empty set gives `IN ()`, which matches
/// nothing. Wrap the query text in `sqlx::AssertSqlSafe`.
pub fn scope_clause(column: &str, scope: &Option<HashSet<Uuid>>) -> (String, Vec<Uuid>) {
    match scope {
        None => (String::new(), Vec::new()),
        Some(set) => {
            let mut ids: Vec<Uuid> = set.iter().copied().collect();
            ids.sort();
            let marks = vec!["?"; ids.len()].join(", ");
            (format!(" AND {column} IN ({marks})"), ids)
        }
    }
}

/// The table that holds the `ref_id` of each scope kind, as a fixed query.
fn ref_exists_sql(kind: ScopeKind) -> &'static str {
    match kind {
        ScopeKind::Department => "SELECT 1 FROM departments WHERE id = ? AND organization_id = ?",
        ScopeKind::WorkLocation => {
            "SELECT 1 FROM work_locations WHERE id = ? AND organization_id = ?"
        }
        ScopeKind::LegalEmployer => {
            "SELECT 1 FROM legal_employers WHERE id = ? AND organization_id = ?"
        }
    }
}

/// Scopes granted to a user. Needs `UsersManage` (humans only).
pub async fn list_user_scopes(
    store: &Store,
    actor: &Actor,
    user_id: Uuid,
) -> Result<Vec<UserScope>> {
    actor.require(Permission::UsersManage)?;
    get_user(store, actor.organization_id, user_id).await?;
    let rows = sqlx::query_as::<_, ScopeRow>(
        "SELECT id, organization_id, user_id, kind, ref_id, created_at FROM user_scopes
         WHERE organization_id = ? AND user_id = ? ORDER BY created_at, id",
    )
    .bind(actor.organization_id)
    .bind(user_id)
    .fetch_all(&store.pool)
    .await
    .map_err(db_err)?;
    rows.into_iter().map(UserScope::try_from).collect()
}

/// Grants a user a scope. Needs `UsersManage` (humans only). The `ref_id` must exist in the
/// same organization, and the pair must not already be granted.
pub async fn add_user_scope(
    store: &Store,
    actor: &Actor,
    user_id: Uuid,
    input: NewUserScope,
) -> Result<UserScope> {
    actor.require(Permission::UsersManage)?;
    get_user(store, actor.organization_id, user_id).await?;
    let mut tx = store.begin().await?;
    let exists: Option<i64> = sqlx::query_scalar(ref_exists_sql(input.kind))
        .bind(input.ref_id)
        .bind(actor.organization_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?;
    if exists.is_none() {
        return Err(Error::Validation(vec![FieldError::new(
            "ref_id",
            "does not exist",
        )]));
    }
    let duplicate: Option<i64> = sqlx::query_scalar(
        "SELECT 1 FROM user_scopes WHERE user_id = ? AND kind = ? AND ref_id = ?",
    )
    .bind(user_id)
    .bind(input.kind.as_str())
    .bind(input.ref_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_err)?;
    if duplicate.is_some() {
        return Err(Error::Conflict("scope already granted".into()));
    }
    let scope = UserScope {
        id: new_id(),
        organization_id: actor.organization_id,
        user_id,
        kind: input.kind,
        ref_id: input.ref_id,
        created_at: now(),
    };
    sqlx::query(
        "INSERT INTO user_scopes (id, organization_id, user_id, kind, ref_id, created_at)
         VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(scope.id)
    .bind(scope.organization_id)
    .bind(scope.user_id)
    .bind(scope.kind.as_str())
    .bind(scope.ref_id)
    .bind(scope.created_at)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    audit::record(
        &mut tx,
        actor,
        "create",
        "user_scope",
        scope.id,
        None::<&()>,
        Some(&scope),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(scope)
}

/// Removes a scope grant. Needs `UsersManage` (humans only). The row is deleted and the
/// deletion is audited with the removed grant as `before`.
pub async fn remove_user_scope(store: &Store, actor: &Actor, id: Uuid) -> Result<()> {
    actor.require(Permission::UsersManage)?;
    let mut tx = store.begin().await?;
    let row = sqlx::query_as::<_, ScopeRow>(
        "SELECT id, organization_id, user_id, kind, ref_id, created_at FROM user_scopes
         WHERE organization_id = ? AND id = ?",
    )
    .bind(actor.organization_id)
    .bind(id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_err)?
    .ok_or(Error::NotFound("user_scope"))?;
    let scope = UserScope::try_from(row)?;
    sqlx::query("DELETE FROM user_scopes WHERE organization_id = ? AND id = ?")
        .bind(actor.organization_id)
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
    audit::record(
        &mut tx,
        actor,
        "delete",
        "user_scope",
        id,
        Some(&scope),
        None::<&()>,
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn unscoped_actor_has_no_scope_set() {
        let store = Store::memory().await.unwrap();
        let mut conn = store.pool.acquire().await.unwrap();
        let owner = Actor::system(Uuid::nil());
        assert!(worker_scope(&mut conn, &owner).await.unwrap().is_none());
    }
}
