//! Document templates (v0.2 WP-209). Reads need `OffersRead`, writes need `TemplatesManage`.
//! Names are unique per organization and kind, case-insensitively (enforced here, since the
//! table has no unique index). No hard deletes: set `active = false`.
use chrono::{DateTime, Utc};
use hrms_core::auth::{Actor, Permission};
use hrms_core::ids::new_id;
use hrms_core::templates::*;
use hrms_core::{Error, Result};
use uuid::Uuid;

use crate::Store;
use crate::audit;
use crate::db::{Tx, db_err, now};

const ENTITY: &str = "template";
const COLS: &str = "id, organization_id, kind, name, body, active, created_at, updated_at";

#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    organization_id: Uuid,
    kind: String,
    name: String,
    body: String,
    active: bool,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

fn into_template(r: Row) -> Result<Template> {
    let kind = TemplateKind::parse(&r.kind)
        .ok_or_else(|| Error::Internal(format!("unknown template kind {}", r.kind)))?;
    Ok(Template {
        id: r.id,
        organization_id: r.organization_id,
        kind,
        name: r.name,
        body: r.body,
        active: r.active,
        created_at: r.created_at,
        updated_at: r.updated_at,
    })
}

fn name_taken(name: &str) -> Error {
    Error::Conflict(format!(
        "a template named {name} already exists for this kind"
    ))
}

/// Whether another active or inactive template of this kind already uses `name`.
async fn name_exists(
    tx: &mut Tx,
    organization_id: Uuid,
    kind: TemplateKind,
    name: &str,
    except: Option<Uuid>,
) -> Result<bool> {
    let count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM templates
         WHERE organization_id = ? AND kind = ? AND lower(name) = lower(?) AND (? IS NULL OR id <> ?)",
    )
    .bind(organization_id)
    .bind(kind.as_str())
    .bind(name)
    .bind(except)
    .bind(except)
    .fetch_one(&mut **tx)
    .await
    .map_err(db_err)?;
    Ok(count > 0)
}

/// Inserts one template inside an open transaction and records the audit entry.
async fn insert_in_tx(tx: &mut Tx, actor: &Actor, input: NewTemplate) -> Result<Template> {
    if name_exists(
        tx,
        actor.organization_id,
        input.kind,
        input.name.trim(),
        None,
    )
    .await?
    {
        return Err(Error::Conflict(format!(
            "a {} template named {} already exists",
            input.kind.as_str(),
            input.name.trim()
        )));
    }
    let t = now();
    let tpl = Template {
        id: new_id(),
        organization_id: actor.organization_id,
        kind: input.kind,
        name: input.name.trim().to_string(),
        body: input.body,
        active: true,
        created_at: t,
        updated_at: t,
    };
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "INSERT INTO templates ({COLS}) VALUES (?, ?, ?, ?, ?, ?, ?, ?)"
    )))
    .bind(tpl.id)
    .bind(tpl.organization_id)
    .bind(tpl.kind.as_str())
    .bind(&tpl.name)
    .bind(&tpl.body)
    .bind(tpl.active)
    .bind(tpl.created_at)
    .bind(tpl.updated_at)
    .execute(&mut **tx)
    .await
    .map_err(db_err)?;
    audit::record(tx, actor, "create", ENTITY, tpl.id, None::<&()>, Some(&tpl)).await?;
    Ok(tpl)
}

/// Creates a template after checking permission and validating the input.
pub async fn create_template(store: &Store, actor: &Actor, input: NewTemplate) -> Result<Template> {
    actor.require(Permission::TemplatesManage)?;
    validate_new_template(&input)?;
    let mut tx = store.begin().await?;
    let tpl = insert_in_tx(&mut tx, actor, input).await?;
    tx.commit().await.map_err(db_err)?;
    Ok(tpl)
}

async fn fetch(store: &Store, actor: &Actor, id: Uuid) -> Result<Template> {
    sqlx::query_as::<_, Row>(sqlx::AssertSqlSafe(format!(
        "SELECT {COLS} FROM templates WHERE organization_id = ? AND id = ?"
    )))
    .bind(actor.organization_id)
    .bind(id)
    .fetch_optional(&store.pool)
    .await
    .map_err(db_err)?
    .ok_or(Error::NotFound(ENTITY))
    .and_then(into_template)
}

/// Fetches one template in the actor's organization.
pub async fn get_template(store: &Store, actor: &Actor, id: Uuid) -> Result<Template> {
    actor.require(Permission::OffersRead)?;
    fetch(store, actor, id).await
}

/// Lists templates, optionally filtered by kind and active state, ordered by kind then name.
pub async fn list_templates(
    store: &Store,
    actor: &Actor,
    kind: Option<TemplateKind>,
    active: Option<bool>,
) -> Result<Vec<Template>> {
    actor.require(Permission::OffersRead)?;
    let rows = sqlx::query_as::<_, Row>(sqlx::AssertSqlSafe(format!(
        "SELECT {COLS} FROM templates
         WHERE organization_id = ? AND (? IS NULL OR kind = ?) AND (? IS NULL OR active = ?)
         ORDER BY kind, name"
    )))
    .bind(actor.organization_id)
    .bind(kind.map(TemplateKind::as_str))
    .bind(kind.map(TemplateKind::as_str))
    .bind(active)
    .bind(active)
    .fetch_all(&store.pool)
    .await
    .map_err(db_err)?;
    rows.into_iter().map(into_template).collect()
}

/// Changes a template's name, body or active flag.
pub async fn update_template(
    store: &Store,
    actor: &Actor,
    id: Uuid,
    input: UpdateTemplate,
) -> Result<Template> {
    actor.require(Permission::TemplatesManage)?;
    validate_update_template(&input)?;
    let before = fetch(store, actor, id).await?;
    let mut after = before.clone();
    if let Some(name) = input.name {
        after.name = name.trim().to_string();
    }
    if let Some(body) = input.body {
        after.body = body;
    }
    if let Some(active) = input.active {
        after.active = active;
    }
    after.updated_at = now();
    let mut tx = store.begin().await?;
    if name_exists(
        &mut tx,
        actor.organization_id,
        after.kind,
        &after.name,
        Some(id),
    )
    .await?
    {
        return Err(name_taken(&after.name));
    }
    sqlx::query(
        "UPDATE templates SET name = ?, body = ?, active = ?, updated_at = ?
         WHERE organization_id = ? AND id = ?",
    )
    .bind(&after.name)
    .bind(&after.body)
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
        ENTITY,
        id,
        Some(&before),
        Some(&after),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(after)
}

/// Inserts the starter templates from `default_templates()` whose name (for that kind) does
/// not exist yet. Returns the templates created by this call; a second call returns none.
pub async fn install_defaults(store: &Store, actor: &Actor) -> Result<Vec<Template>> {
    actor.require(Permission::TemplatesManage)?;
    let mut tx = store.begin().await?;
    let mut created = Vec::new();
    for input in default_templates() {
        validate_new_template(&input)?;
        if name_exists(
            &mut tx,
            actor.organization_id,
            input.kind,
            &input.name,
            None,
        )
        .await?
        {
            continue;
        }
        created.push(insert_in_tx(&mut tx, actor, input).await?);
    }
    tx.commit().await.map_err(db_err)?;
    Ok(created)
}

/// Renders a body with `sample_context()` as a full preview page. Validates the body first.
pub async fn preview(_store: &Store, actor: &Actor, body: &str) -> Result<String> {
    actor.require(Permission::OffersRead)?;
    validate_body(body)?;
    Ok(html_page("Preview", &render_html(body, &sample_context())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{actor_with, setup};
    use hrms_core::auth::AccessRole;

    fn sample(name: &str) -> NewTemplate {
        NewTemplate {
            kind: TemplateKind::OfferLetter,
            name: name.into(),
            body: "# Offer\n\nHi {{ candidate.full_name }}".into(),
        }
    }

    #[tokio::test]
    async fn create_get_list_update_with_audit() {
        let (store, owner) = setup().await;
        let t = create_template(&store, &owner, sample("Standard"))
            .await
            .unwrap();
        assert_eq!(t.name, "Standard");
        assert!(t.active);
        assert_eq!(get_template(&store, &owner, t.id).await.unwrap(), t);

        create_template(
            &store,
            &owner,
            NewTemplate {
                kind: TemplateKind::ContractorAgreement,
                name: "Contract".into(),
                body: "Terms".into(),
            },
        )
        .await
        .unwrap();
        assert_eq!(
            list_templates(&store, &owner, None, None)
                .await
                .unwrap()
                .len(),
            2
        );
        let offers = list_templates(&store, &owner, Some(TemplateKind::OfferLetter), Some(true))
            .await
            .unwrap();
        assert_eq!(offers.len(), 1);
        assert!(
            list_templates(&store, &owner, None, Some(false))
                .await
                .unwrap()
                .is_empty()
        );

        let u = update_template(
            &store,
            &owner,
            t.id,
            UpdateTemplate {
                name: Some("Renamed".into()),
                body: Some("New body".into()),
                active: Some(false),
            },
        )
        .await
        .unwrap();
        assert_eq!(u.name, "Renamed");
        assert_eq!(u.body, "New body");
        assert!(!u.active);

        let log = audit::list(
            &store,
            &owner,
            &audit::AuditQuery {
                entity_id: Some(t.id),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(
            log.iter().map(|l| l.action.as_str()).collect::<Vec<_>>(),
            ["update", "create"]
        );
    }

    #[tokio::test]
    async fn duplicate_name_per_kind_is_conflict_case_insensitive() {
        let (store, owner) = setup().await;
        create_template(&store, &owner, sample("Standard"))
            .await
            .unwrap();
        assert!(matches!(
            create_template(&store, &owner, sample("  standard ")).await,
            Err(Error::Conflict(_))
        ));
        // Same name under another kind is allowed.
        create_template(
            &store,
            &owner,
            NewTemplate {
                kind: TemplateKind::ContractorAgreement,
                name: "Standard".into(),
                body: "Terms".into(),
            },
        )
        .await
        .unwrap();
        // Renaming onto an existing name of the same kind is rejected too.
        let other = create_template(&store, &owner, sample("Other"))
            .await
            .unwrap();
        assert!(matches!(
            update_template(
                &store,
                &owner,
                other.id,
                UpdateTemplate {
                    name: Some("STANDARD".into()),
                    ..Default::default()
                },
            )
            .await,
            Err(Error::Conflict(_))
        ));
    }

    #[tokio::test]
    async fn validation_and_permissions() {
        let (store, owner) = setup().await;
        let bad = NewTemplate {
            body: "{{ nope }}".into(),
            ..sample("Bad")
        };
        assert!(matches!(
            create_template(&store, &owner, bad).await,
            Err(Error::Validation(_))
        ));
        let hr = actor_with(&store, &owner, &[AccessRole::PayrollAdmin]).await;
        // Payroll admins can read offers but not manage templates.
        let t = create_template(&store, &owner, sample("Standard"))
            .await
            .unwrap();
        assert!(get_template(&store, &hr, t.id).await.is_ok());
        assert!(matches!(
            create_template(&store, &hr, sample("Nope")).await,
            Err(Error::Forbidden(_))
        ));
        assert!(matches!(
            update_template(&store, &hr, t.id, UpdateTemplate::default()).await,
            Err(Error::Forbidden(_))
        ));
        let mgr = actor_with(&store, &owner, &[AccessRole::Manager]).await;
        assert!(matches!(
            list_templates(&store, &mgr, None, None).await,
            Err(Error::Forbidden(_))
        ));
    }

    #[tokio::test]
    async fn other_organizations_are_invisible() {
        let (store, owner) = setup().await;
        let t = create_template(&store, &owner, sample("Standard"))
            .await
            .unwrap();
        let other = Actor {
            organization_id: new_id(),
            ..owner.clone()
        };
        assert!(matches!(
            get_template(&store, &other, t.id).await,
            Err(Error::NotFound(_))
        ));
        assert!(
            list_templates(&store, &other, None, None)
                .await
                .unwrap()
                .is_empty()
        );
        assert!(matches!(
            update_template(&store, &other, t.id, UpdateTemplate::default()).await,
            Err(Error::NotFound(_))
        ));
    }

    #[tokio::test]
    async fn install_defaults_twice_creates_then_none() {
        let (store, owner) = setup().await;
        let first = install_defaults(&store, &owner).await.unwrap();
        assert_eq!(first.len(), 2);
        let second = install_defaults(&store, &owner).await.unwrap();
        assert!(second.is_empty());
        assert_eq!(
            list_templates(&store, &owner, None, None)
                .await
                .unwrap()
                .len(),
            2
        );
    }

    #[tokio::test]
    async fn preview_renders_sample_page_and_checks_permission() {
        let (store, owner) = setup().await;
        let page = preview(&store, &owner, "Hi {{ candidate.full_name }}")
            .await
            .unwrap();
        assert!(page.contains("<p>Hi Jane Doe</p>"));
        assert!(page.starts_with("<!DOCTYPE html>"));
        assert!(matches!(
            preview(&store, &owner, "{{ nope }}").await,
            Err(Error::Validation(_))
        ));
        let mgr = actor_with(&store, &owner, &[AccessRole::Manager]).await;
        assert!(matches!(
            preview(&store, &mgr, "x").await,
            Err(Error::Forbidden(_))
        ));
    }
}
