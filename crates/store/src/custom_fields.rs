//! Custom field definitions (WP-105). Admins define extra fields per entity.
//! Definitions are never hard-deleted: set `active = false` instead.
use chrono::{DateTime, Utc};
use hrms_core::auth::{Actor, Permission};
use hrms_core::custom_fields::*;
use hrms_core::ids::new_id;
use hrms_core::{Error, Result};
use uuid::Uuid;

use crate::Store;
use crate::audit;
use crate::db::{db_err, now};

const DEF: &str = "custom_field_def";
const DEF_COLS: &str = "id, organization_id, entity, field_key, label, field_type, options, required, help_text, position, active, created_at, updated_at";

#[derive(sqlx::FromRow)]
struct DefRow {
    id: Uuid,
    organization_id: Uuid,
    entity: String,
    field_key: String,
    label: String,
    field_type: String,
    options: String,
    required: bool,
    help_text: Option<String>,
    position: i64,
    active: bool,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl TryFrom<DefRow> for CustomFieldDef {
    type Error = Error;

    /// Fails only if the database holds a value the CHECK constraints should have rejected.
    fn try_from(r: DefRow) -> Result<Self> {
        Ok(CustomFieldDef {
            id: r.id,
            organization_id: r.organization_id,
            entity: CustomEntity::parse(&r.entity)
                .ok_or_else(|| Error::internal("unknown entity in custom_field_defs"))?,
            key: r.field_key,
            label: r.label,
            field_type: FieldType::parse(&r.field_type)
                .ok_or_else(|| Error::internal("unknown field_type in custom_field_defs"))?,
            options: serde_json::from_str(&r.options).map_err(Error::internal)?,
            required: r.required,
            help_text: r.help_text,
            position: r.position,
            active: r.active,
            created_at: r.created_at,
            updated_at: r.updated_at,
        })
    }
}

/// Trims and drops blank help text.
fn clean_help(h: Option<String>) -> Option<String> {
    h.map(|h| h.trim().to_string()).filter(|h| !h.is_empty())
}

/// Creates a definition. Position defaults to max + 1 within the entity (inactive included).
pub async fn create_custom_field(
    store: &Store,
    actor: &Actor,
    input: NewCustomFieldDef,
) -> Result<CustomFieldDef> {
    actor.require(Permission::OrgWrite)?;
    validate_new_custom_field(&input)?;
    let t = now();
    let options: Vec<String> = input
        .options
        .unwrap_or_default()
        .iter()
        .map(|o| o.trim().to_string())
        .collect();
    let options_json = serde_json::to_string(&options).map_err(Error::internal)?;
    let mut tx = store.begin().await?;
    // Keys are unique per entity, ignoring case (Rust `to_lowercase`, Unicode-aware).
    let keys = sqlx::query_scalar::<_, String>(
        "SELECT field_key FROM custom_field_defs WHERE organization_id = ? AND entity = ?",
    )
    .bind(actor.organization_id)
    .bind(input.entity.as_str())
    .fetch_all(&mut *tx)
    .await
    .map_err(db_err)?;
    let wanted = input.key.to_lowercase();
    if keys.iter().any(|k| k.to_lowercase() == wanted) {
        return Err(Error::Conflict("key already in use".into()));
    }
    let position = match input.position {
        Some(p) => p,
        None => {
            sqlx::query_scalar::<_, i64>(
                "SELECT COALESCE(MAX(position), 0) FROM custom_field_defs WHERE organization_id = ? AND entity = ?",
            )
            .bind(actor.organization_id)
            .bind(input.entity.as_str())
            .fetch_one(&mut *tx)
            .await
            .map_err(db_err)?
                + 1
        }
    };
    let d = CustomFieldDef {
        id: new_id(),
        organization_id: actor.organization_id,
        entity: input.entity,
        key: input.key,
        label: input.label.trim().to_string(),
        field_type: input.field_type,
        options,
        required: input.required.unwrap_or(false),
        help_text: clean_help(input.help_text),
        position,
        active: true,
        created_at: t,
        updated_at: t,
    };
    sqlx::query(
        "INSERT INTO custom_field_defs (id, organization_id, entity, field_key, label, field_type, options, required, help_text, position, active, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(d.id)
    .bind(d.organization_id)
    .bind(d.entity.as_str())
    .bind(&d.key)
    .bind(&d.label)
    .bind(d.field_type.as_str())
    .bind(&options_json)
    .bind(d.required)
    .bind(&d.help_text)
    .bind(d.position)
    .bind(d.active)
    .bind(d.created_at)
    .bind(d.updated_at)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    audit::record(&mut tx, actor, "create", DEF, d.id, None::<&()>, Some(&d)).await?;
    tx.commit().await.map_err(db_err)?;
    Ok(d)
}

/// Fetches one definition in the actor's organization.
pub async fn get_custom_field(store: &Store, actor: &Actor, id: Uuid) -> Result<CustomFieldDef> {
    actor.require(Permission::OrgRead)?;
    sqlx::query_as::<_, DefRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {DEF_COLS} FROM custom_field_defs WHERE organization_id = ? AND id = ?"
    )))
    .bind(actor.organization_id)
    .bind(id)
    .fetch_optional(&store.pool)
    .await
    .map_err(db_err)?
    .map(CustomFieldDef::try_from)
    .transpose()?
    .ok_or(Error::NotFound(DEF))
}

/// Lists definitions ordered by entity, then position. Optionally filtered to one entity.
/// Inactive definitions are listed only when `include_inactive` is set.
pub async fn list_custom_fields(
    store: &Store,
    actor: &Actor,
    entity: Option<CustomEntity>,
    include_inactive: bool,
) -> Result<Vec<CustomFieldDef>> {
    actor.require(Permission::OrgRead)?;
    let entity = entity.map(|e| e.as_str());
    let rows = sqlx::query_as::<_, DefRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {DEF_COLS} FROM custom_field_defs
         WHERE organization_id = ? AND (? IS NULL OR entity = ?) AND (? OR active = 1)
         ORDER BY entity, position, id"
    )))
    .bind(actor.organization_id)
    .bind(entity)
    .bind(entity)
    .bind(include_inactive)
    .fetch_all(&store.pool)
    .await
    .map_err(db_err)?;
    rows.into_iter().map(CustomFieldDef::try_from).collect()
}

/// Active definitions for one entity, in position order. No permission check: for use by
/// other services, which must enforce their own rules.
pub async fn active_defs_for(
    store: &Store,
    organization_id: Uuid,
    entity: CustomEntity,
) -> Result<Vec<CustomFieldDef>> {
    let rows = sqlx::query_as::<_, DefRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {DEF_COLS} FROM custom_field_defs
         WHERE organization_id = ? AND entity = ? AND active = 1
         ORDER BY position, id"
    )))
    .bind(organization_id)
    .bind(entity.as_str())
    .fetch_all(&store.pool)
    .await
    .map_err(db_err)?;
    rows.into_iter().map(CustomFieldDef::try_from).collect()
}

/// Changes a definition. `key` and `field_type` cannot change. Select options may only be added.
pub async fn update_custom_field(
    store: &Store,
    actor: &Actor,
    id: Uuid,
    input: UpdateCustomFieldDef,
) -> Result<CustomFieldDef> {
    actor.require(Permission::OrgWrite)?;
    let before = get_custom_field(store, actor, id).await?;
    validate_update_custom_field(&input, before.field_type)?;
    let mut after = before.clone();
    if let Some(label) = input.label {
        after.label = label.trim().to_string();
    }
    if let Some(options) = input.options {
        let options: Vec<String> = options.iter().map(|o| o.trim().to_string()).collect();
        if before.options.iter().any(|o| !options.contains(o)) {
            return Err(Error::Conflict("options can only be added".into()));
        }
        after.options = options;
    }
    if let Some(required) = input.required {
        after.required = required;
    }
    if let Some(help) = input.help_text {
        after.help_text = clean_help(help);
    }
    if let Some(position) = input.position {
        after.position = position;
    }
    if let Some(active) = input.active {
        after.active = active;
    }
    after.updated_at = now();
    let options_json = serde_json::to_string(&after.options).map_err(Error::internal)?;
    let mut tx = store.begin().await?;
    sqlx::query(
        "UPDATE custom_field_defs SET label = ?, options = ?, required = ?, help_text = ?, position = ?, active = ?, updated_at = ?
         WHERE organization_id = ? AND id = ?",
    )
    .bind(&after.label)
    .bind(&options_json)
    .bind(after.required)
    .bind(&after.help_text)
    .bind(after.position)
    .bind(after.active)
    .bind(after.updated_at)
    .bind(actor.organization_id)
    .bind(id)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    audit::record(
        &mut tx,
        actor,
        "update",
        DEF,
        id,
        Some(&before),
        Some(&after),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(after)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audit::{AuditQuery, list_page as audit_list};
    use crate::db::Page;
    use crate::testing::{actor_with, setup};
    use hrms_core::auth::AccessRole;

    fn text(key: &str) -> NewCustomFieldDef {
        NewCustomFieldDef {
            entity: CustomEntity::Worker,
            key: key.into(),
            label: "Label".into(),
            field_type: FieldType::Text,
            options: None,
            required: None,
            help_text: None,
            position: None,
        }
    }

    fn select(key: &str, options: &[&str]) -> NewCustomFieldDef {
        NewCustomFieldDef {
            field_type: FieldType::Select,
            options: Some(options.iter().map(|s| s.to_string()).collect()),
            ..text(key)
        }
    }

    fn keys(defs: &[CustomFieldDef]) -> Vec<&str> {
        defs.iter().map(|d| d.key.as_str()).collect()
    }

    #[tokio::test]
    async fn create_get_list_update_with_audit() {
        let (store, owner) = setup().await;
        let f = create_custom_field(&store, &owner, text("nickname"))
            .await
            .unwrap();
        assert_eq!(f.position, 1);
        assert!(f.active && !f.required && f.options.is_empty());
        assert_eq!(get_custom_field(&store, &owner, f.id).await.unwrap(), f);
        assert_eq!(
            list_custom_fields(&store, &owner, None, false)
                .await
                .unwrap()
                .len(),
            1
        );

        let u = update_custom_field(
            &store,
            &owner,
            f.id,
            UpdateCustomFieldDef {
                label: Some("  Nickname ".into()),
                required: Some(true),
                help_text: Some(Some("Shown on badges".into())),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(u.label, "Nickname");
        assert!(u.required);
        assert_eq!(u.help_text.as_deref(), Some("Shown on badges"));

        let log = audit_list(
            &store,
            &owner,
            &AuditQuery {
                entity_id: Some(f.id),
                ..Default::default()
            },
            Page {
                limit: 1000,
                offset: 0,
            },
        )
        .await
        .unwrap()
        .0;
        assert_eq!(
            log.iter().map(|l| l.action.as_str()).collect::<Vec<_>>(),
            ["update", "create"]
        );
        assert_eq!(log[0].entity_type, DEF);
    }

    #[tokio::test]
    async fn validation_failure_writes_nothing() {
        let (store, owner) = setup().await;
        let mut bad = text("Bad Key");
        bad.label = " ".into();
        assert!(matches!(
            create_custom_field(&store, &owner, bad).await,
            Err(Error::Validation(_))
        ));
        assert!(
            list_custom_fields(&store, &owner, None, true)
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn position_defaults_and_ordering() {
        let (store, owner) = setup().await;
        create_custom_field(&store, &owner, text("a"))
            .await
            .unwrap();
        let b = create_custom_field(&store, &owner, text("b"))
            .await
            .unwrap();
        assert_eq!(b.position, 2);
        let mut c = text("c");
        c.position = Some(0);
        create_custom_field(&store, &owner, c).await.unwrap();
        let mut ev = text("d");
        ev.entity = CustomEntity::Event;
        create_custom_field(&store, &owner, ev).await.unwrap();

        let workers = list_custom_fields(&store, &owner, Some(CustomEntity::Worker), false)
            .await
            .unwrap();
        assert_eq!(keys(&workers), ["c", "a", "b"]);

        // Default position is max + 1 within the entity, so the event list starts at 1.
        let events = list_custom_fields(&store, &owner, Some(CustomEntity::Event), false)
            .await
            .unwrap();
        assert_eq!(events[0].position, 1);
        assert_eq!(keys(&events), ["d"]);

        let all = list_custom_fields(&store, &owner, None, false)
            .await
            .unwrap();
        assert_eq!(all.len(), 4);
    }

    #[tokio::test]
    async fn duplicate_key_is_conflict_per_entity() {
        let (store, owner) = setup().await;
        create_custom_field(&store, &owner, text("a"))
            .await
            .unwrap();
        assert!(matches!(
            create_custom_field(&store, &owner, text("a")).await,
            Err(Error::Conflict(_))
        ));
        // The same key on another entity is fine.
        let mut other = text("a");
        other.entity = CustomEntity::Shift;
        create_custom_field(&store, &owner, other).await.unwrap();
    }

    #[tokio::test]
    async fn select_options_can_only_be_added() {
        let (store, owner) = setup().await;
        let f = create_custom_field(&store, &owner, select("color", &["red", "blue"]))
            .await
            .unwrap();
        assert!(matches!(
            update_custom_field(
                &store,
                &owner,
                f.id,
                UpdateCustomFieldDef {
                    options: Some(vec!["red".into()]),
                    ..Default::default()
                },
            )
            .await,
            Err(Error::Conflict(_))
        ));
        let grown = update_custom_field(
            &store,
            &owner,
            f.id,
            UpdateCustomFieldDef {
                options: Some(vec!["red".into(), "blue".into(), "green".into()]),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(grown.options, ["red", "blue", "green"]);
        assert_eq!(
            get_custom_field(&store, &owner, f.id)
                .await
                .unwrap()
                .options,
            ["red", "blue", "green"]
        );
    }

    #[tokio::test]
    async fn options_only_on_select() {
        let (store, owner) = setup().await;
        let mut f = text("n");
        f.options = Some(vec!["x".into()]);
        assert!(matches!(
            create_custom_field(&store, &owner, f).await,
            Err(Error::Validation(_))
        ));
    }

    #[tokio::test]
    async fn inactive_hidden_unless_requested() {
        let (store, owner) = setup().await;
        let f = create_custom_field(&store, &owner, text("old"))
            .await
            .unwrap();
        update_custom_field(
            &store,
            &owner,
            f.id,
            UpdateCustomFieldDef {
                active: Some(false),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert!(
            list_custom_fields(&store, &owner, None, false)
                .await
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            list_custom_fields(&store, &owner, None, true)
                .await
                .unwrap()
                .len(),
            1
        );
        assert!(
            active_defs_for(&store, owner.organization_id, CustomEntity::Worker)
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn active_defs_for_orders_by_position() {
        let (store, owner) = setup().await;
        create_custom_field(&store, &owner, text("a"))
            .await
            .unwrap();
        let mut b = text("b");
        b.position = Some(0);
        create_custom_field(&store, &owner, b).await.unwrap();
        let defs = active_defs_for(&store, owner.organization_id, CustomEntity::Worker)
            .await
            .unwrap();
        assert_eq!(keys(&defs), ["b", "a"]);
    }

    #[tokio::test]
    async fn permissions_enforced() {
        let (store, owner) = setup().await;
        let manager = actor_with(&store, &owner, &[AccessRole::Manager]).await;
        assert!(matches!(
            create_custom_field(&store, &manager, text("a")).await,
            Err(Error::Forbidden(_))
        ));
        let f = create_custom_field(&store, &owner, text("a"))
            .await
            .unwrap();
        assert!(matches!(
            update_custom_field(&store, &manager, f.id, UpdateCustomFieldDef::default()).await,
            Err(Error::Forbidden(_))
        ));
        assert!(get_custom_field(&store, &manager, f.id).await.is_ok());
        assert_eq!(
            list_custom_fields(&store, &manager, None, false)
                .await
                .unwrap()
                .len(),
            1
        );
    }

    #[tokio::test]
    async fn other_organizations_are_invisible() {
        let (store, owner) = setup().await;
        let f = create_custom_field(&store, &owner, text("a"))
            .await
            .unwrap();
        let other = Actor {
            organization_id: new_id(),
            ..owner.clone()
        };
        assert!(matches!(
            get_custom_field(&store, &other, f.id).await,
            Err(Error::NotFound(_))
        ));
        assert!(matches!(
            update_custom_field(&store, &other, f.id, UpdateCustomFieldDef::default()).await,
            Err(Error::NotFound(_))
        ));
        assert!(
            list_custom_fields(&store, &other, None, true)
                .await
                .unwrap()
                .is_empty()
        );
        assert!(
            active_defs_for(&store, other.organization_id, CustomEntity::Worker)
                .await
                .unwrap()
                .is_empty()
        );
    }
}
