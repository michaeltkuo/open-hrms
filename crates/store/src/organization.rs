//! REFERENCE SLICE (WP-000): legal employers and work locations.
//! New modules copy this file's structure: Row struct → From<Row> → create/get/list/update → tests.
//! No hard deletes for HR records: set `active = false` instead.
use chrono::{DateTime, Utc};
use hrms_core::auth::{Actor, Permission};
use hrms_core::ids::new_id;
use hrms_core::organization::*;
use hrms_core::{Error, Result};
use uuid::Uuid;

use crate::Store;
use crate::audit;
use crate::db::{db_err, now};

const EMPLOYER: &str = "legal_employer";
const LOCATION: &str = "work_location";

// ---------- legal employers ----------

/// True when another legal employer in the organization already has this name (case-insensitive,
/// Unicode-aware). `except` is the employer being changed. Inactive employers count.
async fn employer_name_taken(
    conn: &mut sqlx::sqlite::SqliteConnection,
    org: Uuid,
    name: &str,
    except: Option<Uuid>,
) -> Result<bool> {
    let rows = sqlx::query_as::<_, (Uuid, String)>(
        "SELECT id, name FROM legal_employers WHERE organization_id = ?",
    )
    .bind(org)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;
    let wanted = name.to_lowercase();
    Ok(rows
        .iter()
        .any(|(id, n)| Some(*id) != except && n.to_lowercase() == wanted))
}

/// True when another active legal employer already has this EIN.
async fn active_ein_taken(
    conn: &mut sqlx::sqlite::SqliteConnection,
    org: Uuid,
    ein: &str,
    except: Option<Uuid>,
) -> Result<bool> {
    let (count,): (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM legal_employers
         WHERE organization_id = ? AND active = 1 AND ein = ? AND id IS NOT ?",
    )
    .bind(org)
    .bind(ein)
    .bind(except)
    .fetch_one(&mut *conn)
    .await
    .map_err(db_err)?;
    Ok(count > 0)
}

/// True when another work location under the same employer already has this name
/// (case-insensitive, Unicode-aware). Inactive locations count.
async fn location_name_taken(
    conn: &mut sqlx::sqlite::SqliteConnection,
    org: Uuid,
    employer_id: Uuid,
    name: &str,
    except: Option<Uuid>,
) -> Result<bool> {
    let rows = sqlx::query_as::<_, (Uuid, String)>(
        "SELECT id, name FROM work_locations WHERE organization_id = ? AND legal_employer_id = ?",
    )
    .bind(org)
    .bind(employer_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;
    let wanted = name.to_lowercase();
    Ok(rows
        .iter()
        .any(|(id, n)| Some(*id) != except && n.to_lowercase() == wanted))
}

fn name_in_use(field: &str) -> Error {
    Error::Conflict(format!("{field} already in use"))
}

#[derive(sqlx::FromRow)]
struct EmployerRow {
    id: Uuid,
    organization_id: Uuid,
    name: String,
    ein: Option<String>,
    address_line1: String,
    address_line2: Option<String>,
    address_city: String,
    address_state: String,
    address_postal_code: String,
    active: bool,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl From<EmployerRow> for LegalEmployer {
    fn from(r: EmployerRow) -> Self {
        LegalEmployer {
            id: r.id,
            organization_id: r.organization_id,
            name: r.name,
            ein: r.ein,
            address: Address {
                line1: r.address_line1,
                line2: r.address_line2,
                city: r.address_city,
                state: r.address_state,
                postal_code: r.address_postal_code,
            },
            active: r.active,
            created_at: r.created_at,
            updated_at: r.updated_at,
        }
    }
}

const EMPLOYER_COLS: &str = "id, organization_id, name, ein, address_line1, address_line2, address_city, address_state, address_postal_code, active, created_at, updated_at";

pub async fn create_legal_employer(
    store: &Store,
    actor: &Actor,
    input: NewLegalEmployer,
) -> Result<LegalEmployer> {
    actor.require(Permission::OrgWrite)?;
    validate_new_legal_employer(&input)?;
    let t = now();
    let e = LegalEmployer {
        id: new_id(),
        organization_id: actor.organization_id,
        name: input.name.trim().to_string(),
        ein: input.ein,
        address: input.address,
        active: true,
        created_at: t,
        updated_at: t,
    };
    let mut tx = store.begin().await?;
    if employer_name_taken(&mut tx, actor.organization_id, &e.name, None).await? {
        return Err(name_in_use("name"));
    }
    if let Some(ein) = &e.ein
        && active_ein_taken(&mut tx, actor.organization_id, ein, None).await?
    {
        return Err(name_in_use("ein"));
    }
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "INSERT INTO legal_employers ({EMPLOYER_COLS}) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"
    )))
    .bind(e.id)
    .bind(e.organization_id)
    .bind(&e.name)
    .bind(&e.ein)
    .bind(&e.address.line1)
    .bind(&e.address.line2)
    .bind(&e.address.city)
    .bind(&e.address.state)
    .bind(&e.address.postal_code)
    .bind(e.active)
    .bind(e.created_at)
    .bind(e.updated_at)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    audit::record(
        &mut tx,
        actor,
        "create",
        EMPLOYER,
        e.id,
        None::<&()>,
        Some(&e),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(e)
}

pub async fn get_legal_employer(store: &Store, actor: &Actor, id: Uuid) -> Result<LegalEmployer> {
    actor.require(Permission::OrgRead)?;
    sqlx::query_as::<_, EmployerRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {EMPLOYER_COLS} FROM legal_employers WHERE organization_id = ? AND id = ?"
    )))
    .bind(actor.organization_id)
    .bind(id)
    .fetch_optional(&store.pool)
    .await
    .map_err(db_err)?
    .map(Into::into)
    .ok_or(Error::NotFound(EMPLOYER))
}

pub async fn list_legal_employers(store: &Store, actor: &Actor) -> Result<Vec<LegalEmployer>> {
    actor.require(Permission::OrgRead)?;
    let rows = sqlx::query_as::<_, EmployerRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {EMPLOYER_COLS} FROM legal_employers WHERE organization_id = ? ORDER BY name"
    )))
    .bind(actor.organization_id)
    .fetch_all(&store.pool)
    .await
    .map_err(db_err)?;
    Ok(rows.into_iter().map(Into::into).collect())
}

pub async fn update_legal_employer(
    store: &Store,
    actor: &Actor,
    id: Uuid,
    input: UpdateLegalEmployer,
) -> Result<LegalEmployer> {
    actor.require(Permission::OrgWrite)?;
    validate_update_legal_employer(&input)?;
    let before = get_legal_employer(store, actor, id).await?;
    let mut after = before.clone();
    if let Some(name) = input.name {
        after.name = name.trim().to_string();
    }
    if let Some(ein) = input.ein {
        after.ein = ein;
    }
    if let Some(address) = input.address {
        after.address = address;
    }
    if let Some(active) = input.active {
        after.active = active;
    }
    after.updated_at = now();
    let mut tx = store.begin().await?;
    if after.name != before.name
        && employer_name_taken(&mut tx, actor.organization_id, &after.name, Some(id)).await?
    {
        return Err(name_in_use("name"));
    }
    if let Some(ein) = &after.ein
        && after.active
        && (after.ein != before.ein || after.active != before.active)
        && active_ein_taken(&mut tx, actor.organization_id, ein, Some(id)).await?
    {
        return Err(name_in_use("ein"));
    }
    sqlx::query(
        "UPDATE legal_employers SET name = ?, ein = ?, address_line1 = ?, address_line2 = ?, address_city = ?, address_state = ?,
         address_postal_code = ?, active = ?, updated_at = ? WHERE organization_id = ? AND id = ?",
    )
    .bind(&after.name)
    .bind(&after.ein)
    .bind(&after.address.line1)
    .bind(&after.address.line2)
    .bind(&after.address.city)
    .bind(&after.address.state)
    .bind(&after.address.postal_code)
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
        EMPLOYER,
        id,
        Some(&before),
        Some(&after),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(after)
}

// ---------- work locations ----------

#[derive(sqlx::FromRow)]
struct LocationRow {
    id: Uuid,
    organization_id: Uuid,
    legal_employer_id: Uuid,
    name: String,
    address_line1: String,
    address_line2: Option<String>,
    address_city: String,
    address_state: String,
    address_postal_code: String,
    time_zone: String,
    active: bool,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl From<LocationRow> for WorkLocation {
    fn from(r: LocationRow) -> Self {
        WorkLocation {
            id: r.id,
            organization_id: r.organization_id,
            legal_employer_id: r.legal_employer_id,
            name: r.name,
            address: Address {
                line1: r.address_line1,
                line2: r.address_line2,
                city: r.address_city,
                state: r.address_state,
                postal_code: r.address_postal_code,
            },
            time_zone: r.time_zone,
            active: r.active,
            created_at: r.created_at,
            updated_at: r.updated_at,
        }
    }
}

const LOCATION_COLS: &str = "id, organization_id, legal_employer_id, name, address_line1, address_line2, address_city, address_state, address_postal_code, time_zone, active, created_at, updated_at";

/// Work locations can only be created or changed under an active legal employer (WP-113).
fn require_active_employer(employer: &LegalEmployer) -> Result<()> {
    if employer.active {
        Ok(())
    } else {
        Err(Error::Validation(vec![hrms_core::FieldError::new(
            "legal_employer_id",
            "is inactive",
        )]))
    }
}

pub async fn create_work_location(
    store: &Store,
    actor: &Actor,
    input: NewWorkLocation,
) -> Result<WorkLocation> {
    actor.require(Permission::OrgWrite)?;
    validate_new_work_location(&input)?;
    // Cross-entity check: the employer must exist in this organization and be active (WP-113).
    let employer = get_legal_employer(store, actor, input.legal_employer_id)
        .await
        .map_err(|_| {
            Error::Validation(vec![hrms_core::FieldError::new(
                "legal_employer_id",
                "does not exist",
            )])
        })?;
    require_active_employer(&employer)?;
    let t = now();
    let l = WorkLocation {
        id: new_id(),
        organization_id: actor.organization_id,
        legal_employer_id: input.legal_employer_id,
        name: input.name.trim().to_string(),
        address: input.address,
        time_zone: input.time_zone,
        active: true,
        created_at: t,
        updated_at: t,
    };
    let mut tx = store.begin().await?;
    if location_name_taken(
        &mut tx,
        actor.organization_id,
        l.legal_employer_id,
        &l.name,
        None,
    )
    .await?
    {
        return Err(name_in_use("name"));
    }
    sqlx::query(sqlx::AssertSqlSafe(format!("INSERT INTO work_locations ({LOCATION_COLS}) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)")))
        .bind(l.id)
        .bind(l.organization_id)
        .bind(l.legal_employer_id)
        .bind(&l.name)
        .bind(&l.address.line1)
        .bind(&l.address.line2)
        .bind(&l.address.city)
        .bind(&l.address.state)
        .bind(&l.address.postal_code)
        .bind(&l.time_zone)
        .bind(l.active)
        .bind(l.created_at)
        .bind(l.updated_at)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
    audit::record(
        &mut tx,
        actor,
        "create",
        LOCATION,
        l.id,
        None::<&()>,
        Some(&l),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(l)
}

pub async fn get_work_location(store: &Store, actor: &Actor, id: Uuid) -> Result<WorkLocation> {
    actor.require(Permission::OrgRead)?;
    sqlx::query_as::<_, LocationRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {LOCATION_COLS} FROM work_locations WHERE organization_id = ? AND id = ?"
    )))
    .bind(actor.organization_id)
    .bind(id)
    .fetch_optional(&store.pool)
    .await
    .map_err(db_err)?
    .map(Into::into)
    .ok_or(Error::NotFound(LOCATION))
}

pub async fn list_work_locations(store: &Store, actor: &Actor) -> Result<Vec<WorkLocation>> {
    actor.require(Permission::OrgRead)?;
    let rows = sqlx::query_as::<_, LocationRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {LOCATION_COLS} FROM work_locations WHERE organization_id = ? ORDER BY name"
    )))
    .bind(actor.organization_id)
    .fetch_all(&store.pool)
    .await
    .map_err(db_err)?;
    Ok(rows.into_iter().map(Into::into).collect())
}

pub async fn update_work_location(
    store: &Store,
    actor: &Actor,
    id: Uuid,
    input: UpdateWorkLocation,
) -> Result<WorkLocation> {
    actor.require(Permission::OrgWrite)?;
    validate_update_work_location(&input)?;
    let before = get_work_location(store, actor, id).await?;
    // The location's legal employer must be active (WP-113). The one exception: a change
    // whose only effect is deactivating the location (WP-515) is allowed, so a location
    // under a closed employer can still be retired.
    let only_deactivates = input.active == Some(false)
        && input.name.is_none()
        && input.address.is_none()
        && input.time_zone.is_none();
    if !only_deactivates {
        require_active_employer(
            &get_legal_employer(store, actor, before.legal_employer_id).await?,
        )?;
    }
    let mut after = before.clone();
    if let Some(name) = input.name {
        after.name = name.trim().to_string();
    }
    if let Some(address) = input.address {
        after.address = address;
    }
    if let Some(tz) = input.time_zone {
        after.time_zone = tz;
    }
    if let Some(active) = input.active {
        after.active = active;
    }
    after.updated_at = now();
    let mut tx = store.begin().await?;
    if after.name != before.name
        && location_name_taken(
            &mut tx,
            actor.organization_id,
            before.legal_employer_id,
            &after.name,
            Some(id),
        )
        .await?
    {
        return Err(name_in_use("name"));
    }
    sqlx::query(
        "UPDATE work_locations SET name = ?, address_line1 = ?, address_line2 = ?, address_city = ?, address_state = ?,
         address_postal_code = ?, time_zone = ?, active = ?, updated_at = ? WHERE organization_id = ? AND id = ?",
    )
    .bind(&after.name)
    .bind(&after.address.line1)
    .bind(&after.address.line2)
    .bind(&after.address.city)
    .bind(&after.address.state)
    .bind(&after.address.postal_code)
    .bind(&after.time_zone)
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
        LOCATION,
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

    pub fn sample_employer() -> NewLegalEmployer {
        NewLegalEmployer {
            name: "Studio LLC".into(),
            ein: Some("12-3456789".into()),
            address: Address {
                line1: "1 Main St".into(),
                line2: None,
                city: "Orlando".into(),
                state: "FL".into(),
                postal_code: "32801".into(),
            },
        }
    }

    #[tokio::test]
    async fn create_get_list_update_with_audit() {
        let (store, owner) = setup().await;
        let e = create_legal_employer(&store, &owner, sample_employer())
            .await
            .unwrap();
        assert_eq!(get_legal_employer(&store, &owner, e.id).await.unwrap(), e);
        assert_eq!(list_legal_employers(&store, &owner).await.unwrap().len(), 1);

        let u = update_legal_employer(
            &store,
            &owner,
            e.id,
            UpdateLegalEmployer {
                name: Some("Studio Inc".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(u.name, "Studio Inc");

        let log = audit_list(
            &store,
            &owner,
            &AuditQuery {
                entity_id: Some(e.id),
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
    }

    #[tokio::test]
    async fn permissions_enforced() {
        let (store, owner) = setup().await;
        let manager = actor_with(&store, &owner, &[AccessRole::Manager]).await;
        assert!(matches!(
            create_legal_employer(&store, &manager, sample_employer()).await,
            Err(Error::Forbidden(_))
        ));
        let e = create_legal_employer(&store, &owner, sample_employer())
            .await
            .unwrap();
        assert!(get_legal_employer(&store, &manager, e.id).await.is_ok());
    }

    #[tokio::test]
    async fn other_organizations_are_invisible() {
        let (store, owner) = setup().await;
        let e = create_legal_employer(&store, &owner, sample_employer())
            .await
            .unwrap();
        let other = Actor {
            organization_id: hrms_core::ids::new_id(),
            ..owner.clone()
        };
        assert!(matches!(
            get_legal_employer(&store, &other, e.id).await,
            Err(Error::NotFound(_))
        ));
        assert!(
            list_legal_employers(&store, &other)
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn location_requires_active_employer() {
        let (store, owner) = setup().await;
        let e = create_legal_employer(&store, &owner, sample_employer())
            .await
            .unwrap();
        let l = create_work_location(
            &store,
            &owner,
            NewWorkLocation {
                legal_employer_id: e.id,
                name: "HQ".into(),
                address: sample_employer().address,
                time_zone: "America/New_York".into(),
            },
        )
        .await
        .unwrap();
        update_legal_employer(
            &store,
            &owner,
            e.id,
            UpdateLegalEmployer {
                active: Some(false),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        // Neither a new location nor a change to an existing one is allowed under an inactive employer.
        let new_location = NewWorkLocation {
            legal_employer_id: e.id,
            name: "Annex".into(),
            address: sample_employer().address,
            time_zone: "America/New_York".into(),
        };
        let Err(Error::Validation(errs)) = create_work_location(&store, &owner, new_location).await
        else {
            panic!("inactive employer must be rejected")
        };
        assert_eq!(errs[0].field, "legal_employer_id");
        assert!(matches!(
            update_work_location(
                &store,
                &owner,
                l.id,
                UpdateWorkLocation {
                    name: Some("Renamed".into()),
                    ..Default::default()
                },
            )
            .await,
            Err(Error::Validation(_))
        ));
        // Reactivating, or deactivating together with another change, is still refused.
        for refused in [
            UpdateWorkLocation {
                active: Some(true),
                ..Default::default()
            },
            UpdateWorkLocation {
                name: Some("Renamed".into()),
                active: Some(false),
                ..Default::default()
            },
        ] {
            assert!(matches!(
                update_work_location(&store, &owner, l.id, refused).await,
                Err(Error::Validation(_))
            ));
        }
        // The only change being `active: false` is allowed, and it is audited as usual.
        let retired = update_work_location(
            &store,
            &owner,
            l.id,
            UpdateWorkLocation {
                active: Some(false),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert!(!retired.active);
        assert_eq!(retired.name, "HQ");
    }

    #[tokio::test]
    async fn location_requires_existing_employer() {
        let (store, owner) = setup().await;
        let input = NewWorkLocation {
            legal_employer_id: hrms_core::ids::new_id(),
            name: "HQ".into(),
            address: sample_employer().address,
            time_zone: "America/New_York".into(),
        };
        assert!(matches!(
            create_work_location(&store, &owner, input.clone()).await,
            Err(Error::Validation(_))
        ));
        let e = create_legal_employer(&store, &owner, sample_employer())
            .await
            .unwrap();
        let l = create_work_location(
            &store,
            &owner,
            NewWorkLocation {
                legal_employer_id: e.id,
                ..input
            },
        )
        .await
        .unwrap();
        let l2 = update_work_location(
            &store,
            &owner,
            l.id,
            UpdateWorkLocation {
                active: Some(false),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert!(!l2.active);
        assert_eq!(list_work_locations(&store, &owner).await.unwrap(), vec![l2]);
    }
}
