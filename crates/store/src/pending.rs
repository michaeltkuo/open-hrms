//! Pending agent actions (PLT-8, WP-208). Any actor can queue an action; only a person decides it.
//! See `docs/engineering/v0.2-design.md` ("Pending agent actions").
use chrono::{DateTime, Utc};
use hrms_core::auth::{Actor, Permission};
use hrms_core::ids::new_id;
use hrms_core::pending::*;
use hrms_core::{Error, Result};
use serde_json::{Value, json};
use sqlx::sqlite::SqliteConnection;
use uuid::Uuid;

use crate::Store;
use crate::audit;
use crate::db::{db_err, now};
use crate::notifications::notify_permission_holders;

const ENTITY: &str = "pending_action";
const NOTIFY_KIND: &str = "pending_action";
const LINK: &str = "/pending-actions";

/// What a person decided. The API runs the executor first and records its outcome here.
pub enum Decision {
    /// The executor succeeded; `result` is what it returned.
    Approved { result: Value },
    /// The person rejected it. The note is required.
    Rejected { note: String },
    /// The executor failed; `error` is the message to show.
    Failed { error: String },
}

#[derive(sqlx::FromRow)]
struct PendingRow {
    id: Uuid,
    organization_id: Uuid,
    kind: String,
    summary: String,
    payload: String,
    status: String,
    requested_by: Uuid,
    decided_by: Option<Uuid>,
    decided_at: Option<DateTime<Utc>>,
    decision_note: Option<String>,
    result: Option<String>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl TryFrom<PendingRow> for PendingAction {
    type Error = Error;

    fn try_from(r: PendingRow) -> Result<Self> {
        Ok(PendingAction {
            id: r.id,
            organization_id: r.organization_id,
            kind: r.kind,
            summary: r.summary,
            payload: serde_json::from_str(&r.payload).map_err(Error::internal)?,
            status: PendingStatus::parse(&r.status)
                .ok_or_else(|| Error::Internal(format!("unknown pending status {}", r.status)))?,
            requested_by: r.requested_by,
            decided_by: r.decided_by,
            decided_at: r.decided_at,
            decision_note: r.decision_note,
            result: r
                .result
                .map(|s| serde_json::from_str(&s).map_err(Error::internal))
                .transpose()?,
            created_at: r.created_at,
            updated_at: r.updated_at,
        })
    }
}

const COLS: &str = "id, organization_id, kind, summary, payload, status, requested_by, decided_by, decided_at, decision_note, result, created_at, updated_at";

/// Queues an operation for a person. Any authenticated actor may call this (normally an agent).
/// Users holding `notify_permission` are told in the app. The requester is `actor.user_id`.
pub async fn create_pending(
    store: &Store,
    actor: &Actor,
    kind: &str,
    summary: &str,
    payload: Value,
    notify_permission: Permission,
) -> Result<PendingAction> {
    validate_new_pending(kind, summary)?;
    let t = now();
    let p = PendingAction {
        id: new_id(),
        organization_id: actor.organization_id,
        kind: kind.trim().to_string(),
        summary: summary.trim().to_string(),
        payload,
        status: PendingStatus::Pending,
        requested_by: actor.user_id,
        decided_by: None,
        decided_at: None,
        decision_note: None,
        result: None,
        created_at: t,
        updated_at: t,
    };
    let payload_json = serde_json::to_string(&p.payload).map_err(Error::internal)?;
    let mut tx = store.begin().await?;
    sqlx::query(
        "INSERT INTO pending_actions (id, organization_id, kind, summary, payload, status, requested_by, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, 'pending', ?, ?, ?)",
    )
    .bind(p.id)
    .bind(p.organization_id)
    .bind(&p.kind)
    .bind(&p.summary)
    .bind(payload_json)
    .bind(p.requested_by)
    .bind(p.created_at)
    .bind(p.updated_at)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    audit::record(
        &mut tx,
        actor,
        "create",
        ENTITY,
        p.id,
        None::<&()>,
        Some(&p),
    )
    .await?;
    notify_permission_holders(
        &mut tx,
        actor.organization_id,
        notify_permission,
        NOTIFY_KIND,
        "Action needs a decision",
        &p.summary,
        Some(LINK),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(p)
}

/// Pending actions, oldest first. Optionally only one status. People with `OrgRead` only; agents get Forbidden.
pub async fn list_pending(
    store: &Store,
    actor: &Actor,
    status: Option<PendingStatus>,
) -> Result<Vec<PendingAction>> {
    require_human_reader(actor)?;
    let status = status.map(PendingStatus::as_str);
    let rows = sqlx::query_as::<_, PendingRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {COLS} FROM pending_actions
         WHERE organization_id = ? AND (? IS NULL OR status = ?)
         ORDER BY created_at, id"
    )))
    .bind(actor.organization_id)
    .bind(status)
    .bind(status)
    .fetch_all(&store.pool)
    .await
    .map_err(db_err)?;
    rows.into_iter().map(PendingAction::try_from).collect()
}

/// One pending action. People with `OrgRead` only; agents get Forbidden.
pub async fn get_pending(store: &Store, actor: &Actor, id: Uuid) -> Result<PendingAction> {
    require_human_reader(actor)?;
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    load(&mut conn, actor.organization_id, id).await
}

/// Records a person's decision. Only a person may decide (Forbidden for agents). The action must still
/// be `Pending` (Conflict otherwise). A rejection needs a note. Audited in the same transaction.
pub async fn decide(
    store: &Store,
    actor: &Actor,
    id: Uuid,
    outcome: Decision,
) -> Result<PendingAction> {
    if !actor.is_human() {
        return Err(Error::Forbidden(
            "only a person can decide a pending action".into(),
        ));
    }
    let (status, decision_note, result) = match outcome {
        Decision::Approved { result } => (PendingStatus::Approved, None, Some(result)),
        Decision::Rejected { note } => {
            validate_rejection_note(&note)?;
            (PendingStatus::Rejected, Some(note.trim().to_string()), None)
        }
        Decision::Failed { error } => {
            (PendingStatus::Failed, None, Some(json!({ "error": error })))
        }
    };
    let mut tx = store.begin().await?;
    let before = load(&mut tx, actor.organization_id, id).await?;
    if before.status != PendingStatus::Pending {
        return Err(Error::Conflict(format!(
            "pending action is {}, not pending",
            before.status.as_str()
        )));
    }
    let t = now();
    let mut after = before.clone();
    after.status = status;
    after.decided_by = Some(actor.user_id);
    after.decided_at = Some(t);
    after.decision_note = decision_note;
    after.result = result;
    after.updated_at = t;
    let result_json = after
        .result
        .as_ref()
        .map(|v| serde_json::to_string(v).map_err(Error::internal))
        .transpose()?;
    sqlx::query(
        "UPDATE pending_actions SET status = ?, decided_by = ?, decided_at = ?, decision_note = ?, result = ?, updated_at = ?
         WHERE organization_id = ? AND id = ?",
    )
    .bind(after.status.as_str())
    .bind(after.decided_by)
    .bind(after.decided_at)
    .bind(&after.decision_note)
    .bind(result_json)
    .bind(after.updated_at)
    .bind(actor.organization_id)
    .bind(id)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    audit::record(
        &mut tx,
        actor,
        "decide",
        ENTITY,
        id,
        Some(&before),
        Some(&after),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(after)
}

/// Reading pending actions is for people with `OrgRead`. Agents never read the queue.
fn require_human_reader(actor: &Actor) -> Result<()> {
    if !actor.is_human() {
        return Err(Error::Forbidden(
            "pending actions are read by people".into(),
        ));
    }
    actor.require(Permission::OrgRead)
}

async fn load(
    conn: &mut SqliteConnection,
    organization_id: Uuid,
    id: Uuid,
) -> Result<PendingAction> {
    sqlx::query_as::<_, PendingRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {COLS} FROM pending_actions WHERE organization_id = ? AND id = ?"
    )))
    .bind(organization_id)
    .bind(id)
    .fetch_optional(conn)
    .await
    .map_err(db_err)?
    .ok_or(Error::NotFound(ENTITY))?
    .try_into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notifications::list_notifications;
    use crate::testing::{actor_with, setup};
    use crate::users::{authenticate, create_token};
    use hrms_core::auth::{AccessRole, ActorType};
    use hrms_core::notifications::Page;

    /// An agent token acting for `owner`'s user.
    async fn agent(store: &Store, owner: &Actor) -> Actor {
        let t = create_token(store, owner, owner.user_id, "agent", ActorType::Agent)
            .await
            .unwrap();
        authenticate(store, &t).await.unwrap()
    }

    async fn queue(store: &Store, requester: &Actor) -> PendingAction {
        create_pending(
            store,
            requester,
            "personnel_action.approve",
            "Approve role_change for Ada Lovelace effective 2099-01-01",
            json!({ "id": new_id(), "decision_note": null }),
            Permission::PersonnelActionsApprove,
        )
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn agent_queues_and_person_approves_with_audit() {
        let (store, owner) = setup().await;
        let bot = agent(&store, &owner).await;
        let p = queue(&store, &bot).await;
        assert_eq!(p.status, PendingStatus::Pending);
        assert_eq!(p.requested_by, owner.user_id);

        let done = decide(
            &store,
            &owner,
            p.id,
            Decision::Approved {
                result: json!({ "status": "approved" }),
            },
        )
        .await
        .unwrap();
        assert_eq!(done.status, PendingStatus::Approved);
        assert_eq!(done.decided_by, Some(owner.user_id));
        assert_eq!(done.result, Some(json!({ "status": "approved" })));
        assert_eq!(get_pending(&store, &owner, p.id).await.unwrap(), done);

        let log = crate::audit::list(
            &store,
            &owner,
            &crate::audit::AuditQuery {
                entity_id: Some(p.id),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let actions: Vec<_> = log.iter().map(|l| l.action.as_str()).collect();
        assert_eq!(actions, ["decide", "create"]);
    }

    #[tokio::test]
    async fn only_people_decide_and_only_once() {
        let (store, owner) = setup().await;
        let bot = agent(&store, &owner).await;
        let p = queue(&store, &bot).await;
        assert!(matches!(
            decide(&store, &bot, p.id, Decision::Approved { result: json!({}) }).await,
            Err(Error::Forbidden(_))
        ));
        decide(
            &store,
            &owner,
            p.id,
            Decision::Failed {
                error: "boom".into(),
            },
        )
        .await
        .unwrap();
        assert!(matches!(
            decide(
                &store,
                &owner,
                p.id,
                Decision::Rejected {
                    note: "late".into()
                }
            )
            .await,
            Err(Error::Conflict(_))
        ));
    }

    #[tokio::test]
    async fn rejection_needs_a_note() {
        let (store, owner) = setup().await;
        let p = queue(&store, &owner).await;
        assert!(matches!(
            decide(
                &store,
                &owner,
                p.id,
                Decision::Rejected { note: "  ".into() }
            )
            .await,
            Err(Error::Validation(_))
        ));
        let r = decide(
            &store,
            &owner,
            p.id,
            Decision::Rejected {
                note: "duplicate".into(),
            },
        )
        .await
        .unwrap();
        assert_eq!(r.status, PendingStatus::Rejected);
        assert_eq!(r.decision_note.as_deref(), Some("duplicate"));
    }

    #[tokio::test]
    async fn failure_is_recorded_as_error_result() {
        let (store, owner) = setup().await;
        let p = queue(&store, &owner).await;
        let f = decide(
            &store,
            &owner,
            p.id,
            Decision::Failed {
                error: "action is cancelled".into(),
            },
        )
        .await
        .unwrap();
        assert_eq!(f.status, PendingStatus::Failed);
        assert_eq!(f.result, Some(json!({ "error": "action is cancelled" })));
    }

    #[tokio::test]
    async fn list_filters_by_status_and_agents_cannot_read() {
        let (store, owner) = setup().await;
        let bot = agent(&store, &owner).await;
        let a = queue(&store, &bot).await;
        let _b = queue(&store, &bot).await;
        decide(
            &store,
            &owner,
            a.id,
            Decision::Rejected { note: "no".into() },
        )
        .await
        .unwrap();
        assert_eq!(list_pending(&store, &owner, None).await.unwrap().len(), 2);
        let pending = list_pending(&store, &owner, Some(PendingStatus::Pending))
            .await
            .unwrap();
        assert_eq!(pending.len(), 1);
        assert!(matches!(
            list_pending(&store, &bot, None).await,
            Err(Error::Forbidden(_))
        ));
        assert!(matches!(
            get_pending(&store, &bot, a.id).await,
            Err(Error::Forbidden(_))
        ));
    }

    #[tokio::test]
    async fn permission_holders_are_notified() {
        let (store, owner) = setup().await;
        let p = queue(&store, &owner).await;
        let n = list_notifications(&store, &owner, false, Page::default())
            .await
            .unwrap();
        assert_eq!(n.len(), 1);
        assert_eq!(n[0].kind, "pending_action");
        assert_eq!(n[0].link.as_deref(), Some("/pending-actions"));

        // A manager does not hold PersonnelActionsApprove, so gets nothing.
        let manager = actor_with(&store, &owner, &[AccessRole::Manager]).await;
        assert!(
            list_notifications(&store, &manager, false, Page::default())
                .await
                .unwrap()
                .is_empty()
        );
        assert_eq!(p.kind, "personnel_action.approve");
    }

    #[tokio::test]
    async fn other_organizations_are_invisible() {
        let (store, owner) = setup().await;
        let p = queue(&store, &owner).await;
        let other = Actor {
            organization_id: new_id(),
            ..owner.clone()
        };
        assert!(matches!(
            get_pending(&store, &other, p.id).await,
            Err(Error::NotFound(_))
        ));
        assert!(list_pending(&store, &other, None).await.unwrap().is_empty());
    }
}
