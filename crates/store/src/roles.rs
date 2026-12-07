//! Job roles (WP-101, PRD §6.3). Copies the shape of `organization.rs`:
//! Row struct → TryFrom<Row> → create/get/list/update → tests.
//! No hard deletes: set `active = false` instead.
use chrono::{DateTime, Utc};
use hrms_core::auth::{Actor, Permission};
use hrms_core::ids::new_id;
use hrms_core::money::Cents;
use hrms_core::roles::*;
use hrms_core::{Error, Result};
use uuid::Uuid;

use crate::Store;
use crate::audit;
use crate::db::{db_err, now};

const ENTITY: &str = "job_role";

#[derive(sqlx::FromRow)]
struct JobRoleRow {
    id: Uuid,
    organization_id: Uuid,
    name: String,
    description: Option<String>,
    default_pay_basis: String,
    default_rate_cents: Option<i64>,
    eligibility: String,
    workers_comp_code: Option<String>,
    eeo1_category: Option<String>,
    flsa_exempt_eligible: bool,
    active: bool,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

/// Stored enum strings are guaranteed by the table's CHECK constraints, so a parse
/// failure here means the database was changed outside the application.
impl TryFrom<JobRoleRow> for JobRole {
    type Error = Error;

    fn try_from(r: JobRoleRow) -> Result<Self> {
        let bad =
            |col: &str, v: &str| Error::internal(format!("job_roles.{col} has bad value {v:?}"));
        Ok(JobRole {
            id: r.id,
            organization_id: r.organization_id,
            name: r.name,
            description: r.description,
            default_pay_basis: PayBasis::parse(&r.default_pay_basis)
                .ok_or_else(|| bad("default_pay_basis", &r.default_pay_basis))?,
            default_rate: r.default_rate_cents.map(Cents),
            eligibility: WorkerEligibility::parse(&r.eligibility)
                .ok_or_else(|| bad("eligibility", &r.eligibility))?,
            workers_comp_code: r.workers_comp_code,
            eeo1_category: match r.eeo1_category {
                Some(v) => Some(Eeo1Category::parse(&v).ok_or_else(|| bad("eeo1_category", &v))?),
                None => None,
            },
            flsa_exempt_eligible: r.flsa_exempt_eligible,
            active: r.active,
            created_at: r.created_at,
            updated_at: r.updated_at,
        })
    }
}

const COLS: &str = "id, organization_id, name, description, default_pay_basis, default_rate_cents, eligibility, workers_comp_code, eeo1_category, flsa_exempt_eligible, active, created_at, updated_at";

/// True when another job role in the organization (active or not) has this name, compared with
/// Rust's `to_lowercase` so Unicode case folds too. `except` is the role being changed.
async fn role_name_taken(
    conn: &mut sqlx::sqlite::SqliteConnection,
    org: Uuid,
    name: &str,
    except: Option<Uuid>,
) -> Result<bool> {
    let rows = sqlx::query_as::<_, (Uuid, String)>(
        "SELECT id, name FROM job_roles WHERE organization_id = ?",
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

/// Creates a job role. The name must be unique in the organization, ignoring case.
pub async fn create_job_role(store: &Store, actor: &Actor, input: NewJobRole) -> Result<JobRole> {
    actor.require(Permission::OrgWrite)?;
    validate_new_job_role(&input)?;
    let t = now();
    let r = JobRole {
        id: new_id(),
        organization_id: actor.organization_id,
        name: input.name.trim().to_string(),
        description: input.description,
        default_pay_basis: input.default_pay_basis,
        default_rate: input.default_rate,
        eligibility: input.eligibility,
        workers_comp_code: input.workers_comp_code,
        eeo1_category: input.eeo1_category,
        flsa_exempt_eligible: input.flsa_exempt_eligible.unwrap_or(false),
        active: true,
        created_at: t,
        updated_at: t,
    };
    let mut tx = store.begin().await?;
    if role_name_taken(&mut tx, r.organization_id, &r.name, None).await? {
        return Err(Error::Conflict("name already in use".into()));
    }
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "INSERT INTO job_roles ({COLS}) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"
    )))
    .bind(r.id)
    .bind(r.organization_id)
    .bind(&r.name)
    .bind(&r.description)
    .bind(r.default_pay_basis.as_str())
    .bind(r.default_rate.map(|c| c.0))
    .bind(r.eligibility.as_str())
    .bind(&r.workers_comp_code)
    .bind(r.eeo1_category.map(|c| c.as_str()))
    .bind(r.flsa_exempt_eligible)
    .bind(r.active)
    .bind(r.created_at)
    .bind(r.updated_at)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    audit::record(
        &mut tx,
        actor,
        "create",
        ENTITY,
        r.id,
        None::<&()>,
        Some(&r),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(r)
}

pub async fn get_job_role(store: &Store, actor: &Actor, id: Uuid) -> Result<JobRole> {
    actor.require(Permission::OrgRead)?;
    sqlx::query_as::<_, JobRoleRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {COLS} FROM job_roles WHERE organization_id = ? AND id = ?"
    )))
    .bind(actor.organization_id)
    .bind(id)
    .fetch_optional(&store.pool)
    .await
    .map_err(db_err)?
    .ok_or(Error::NotFound(ENTITY))?
    .try_into()
}

/// Lists job roles by name. Inactive roles are hidden unless `include_inactive` is true.
pub async fn list_job_roles(
    store: &Store,
    actor: &Actor,
    include_inactive: bool,
) -> Result<Vec<JobRole>> {
    actor.require(Permission::OrgRead)?;
    let rows = sqlx::query_as::<_, JobRoleRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {COLS} FROM job_roles WHERE organization_id = ? AND (? OR active = 1) ORDER BY name COLLATE NOCASE"
    )))
    .bind(actor.organization_id)
    .bind(include_inactive)
    .fetch_all(&store.pool)
    .await
    .map_err(db_err)?;
    rows.into_iter().map(JobRole::try_from).collect()
}

pub async fn update_job_role(
    store: &Store,
    actor: &Actor,
    id: Uuid,
    input: UpdateJobRole,
) -> Result<JobRole> {
    actor.require(Permission::OrgWrite)?;
    validate_update_job_role(&input)?;
    let before = get_job_role(store, actor, id).await?;
    let mut after = before.clone();
    if let Some(name) = input.name {
        after.name = name.trim().to_string();
    }
    if let Some(description) = input.description {
        after.description = description;
    }
    if let Some(basis) = input.default_pay_basis {
        after.default_pay_basis = basis;
    }
    if let Some(rate) = input.default_rate {
        after.default_rate = rate;
    }
    if let Some(eligibility) = input.eligibility {
        after.eligibility = eligibility;
    }
    if let Some(code) = input.workers_comp_code {
        after.workers_comp_code = code;
    }
    if let Some(category) = input.eeo1_category {
        after.eeo1_category = category;
    }
    if let Some(exempt) = input.flsa_exempt_eligible {
        after.flsa_exempt_eligible = exempt;
    }
    if let Some(active) = input.active {
        after.active = active;
    }
    // The stored pay basis may not be in the input, so check the merged record too.
    check_merged_exempt_rule(after.flsa_exempt_eligible, after.default_pay_basis)?;
    after.updated_at = now();
    let mut tx = store.begin().await?;
    if after.name != before.name
        && role_name_taken(&mut tx, actor.organization_id, &after.name, Some(id)).await?
    {
        return Err(Error::Conflict("name already in use".into()));
    }
    sqlx::query(
        "UPDATE job_roles SET name = ?, description = ?, default_pay_basis = ?, default_rate_cents = ?,
         eligibility = ?, workers_comp_code = ?, eeo1_category = ?, flsa_exempt_eligible = ?,
         active = ?, updated_at = ? WHERE organization_id = ? AND id = ?",
    )
    .bind(&after.name)
    .bind(&after.description)
    .bind(after.default_pay_basis.as_str())
    .bind(after.default_rate.map(|c| c.0))
    .bind(after.eligibility.as_str())
    .bind(&after.workers_comp_code)
    .bind(after.eeo1_category.map(|c| c.as_str()))
    .bind(after.flsa_exempt_eligible)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audit::{AuditQuery, list as audit_list};
    use crate::testing::{actor_with, setup};
    use hrms_core::auth::{AccessRole, Actor};

    fn sample(name: &str) -> NewJobRole {
        NewJobRole {
            name: name.into(),
            description: Some("Assists the lead photographer".into()),
            default_pay_basis: PayBasis::PerEvent,
            default_rate: Some(Cents(15000)),
            eligibility: WorkerEligibility::Both,
            workers_comp_code: Some("8810".into()),
            eeo1_category: Some(Eeo1Category::Professionals),
            flsa_exempt_eligible: None,
        }
    }

    fn rename(name: &str) -> UpdateJobRole {
        UpdateJobRole {
            name: Some(name.into()),
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn create_get_list_update_with_audit() {
        let (store, owner) = setup().await;
        let r = create_job_role(&store, &owner, sample("Second Shooter"))
            .await
            .unwrap();
        assert_eq!(r.organization_id, owner.organization_id);
        assert!(r.active);
        assert!(!r.flsa_exempt_eligible);
        assert_eq!(get_job_role(&store, &owner, r.id).await.unwrap(), r);
        assert_eq!(
            list_job_roles(&store, &owner, false).await.unwrap(),
            vec![r.clone()]
        );

        let u = update_job_role(&store, &owner, r.id, rename("Lead Assistant"))
            .await
            .unwrap();
        assert_eq!(u.name, "Lead Assistant");
        assert_eq!(get_job_role(&store, &owner, r.id).await.unwrap(), u);

        let log = audit_list(
            &store,
            &owner,
            &AuditQuery {
                entity_type: Some("job_role".into()),
                entity_id: Some(r.id),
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
    async fn nullable_fields_can_be_cleared_and_enums_round_trip() {
        let (store, owner) = setup().await;
        let r = create_job_role(&store, &owner, sample("Cashier"))
            .await
            .unwrap();
        let cleared = update_job_role(
            &store,
            &owner,
            r.id,
            UpdateJobRole {
                description: Some(None),
                default_rate: Some(None),
                workers_comp_code: Some(None),
                eeo1_category: Some(None),
                eligibility: Some(WorkerEligibility::Contractors),
                default_pay_basis: Some(PayBasis::ProjectFee),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(cleared.description, None);
        assert_eq!(cleared.default_rate, None);
        assert_eq!(cleared.workers_comp_code, None);
        assert_eq!(cleared.eeo1_category, None);
        assert_eq!(cleared.eligibility, WorkerEligibility::Contractors);
        assert_eq!(cleared.default_pay_basis, PayBasis::ProjectFee);
        assert_eq!(get_job_role(&store, &owner, r.id).await.unwrap(), cleared);
    }

    #[tokio::test]
    async fn duplicate_name_differing_only_in_case_conflicts() {
        let (store, owner) = setup().await;
        create_job_role(&store, &owner, sample("Cashier"))
            .await
            .unwrap();
        assert!(matches!(
            create_job_role(&store, &owner, sample("cashier")).await,
            Err(Error::Conflict(_))
        ));
        let other = create_job_role(&store, &owner, sample("Driver"))
            .await
            .unwrap();
        assert!(matches!(
            update_job_role(&store, &owner, other.id, rename("CASHIER")).await,
            Err(Error::Conflict(_))
        ));
        assert_eq!(list_job_roles(&store, &owner, true).await.unwrap().len(), 2);
    }

    #[tokio::test]
    async fn validation_failure_stores_nothing() {
        let (store, owner) = setup().await;
        let bad = NewJobRole {
            default_rate: Some(Cents(-1)),
            ..sample("Cashier")
        };
        assert!(matches!(
            create_job_role(&store, &owner, bad).await,
            Err(Error::Validation(_))
        ));
        assert!(
            list_job_roles(&store, &owner, true)
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn exempt_rule_checked_against_merged_record() {
        let (store, owner) = setup().await;
        let hourly = create_job_role(&store, &owner, sample("Cashier"))
            .await
            .unwrap();
        // Setting only the exempt flag: the stored basis (hourly) must be checked.
        let err = update_job_role(
            &store,
            &owner,
            hourly.id,
            UpdateJobRole {
                flsa_exempt_eligible: Some(true),
                ..Default::default()
            },
        )
        .await;
        let Err(Error::Validation(fields)) = err else {
            panic!("expected validation error")
        };
        assert_eq!(fields[0].field, "flsa_exempt_eligible");

        let salaried = create_job_role(
            &store,
            &owner,
            NewJobRole {
                default_pay_basis: PayBasis::Salary,
                flsa_exempt_eligible: Some(true),
                ..sample("Studio Manager")
            },
        )
        .await
        .unwrap();
        assert!(salaried.flsa_exempt_eligible);
        // Changing the basis away from salary while still exempt must fail.
        assert!(matches!(
            update_job_role(
                &store,
                &owner,
                salaried.id,
                UpdateJobRole {
                    default_pay_basis: Some(PayBasis::Hourly),
                    ..Default::default()
                },
            )
            .await,
            Err(Error::Validation(_))
        ));
    }

    #[tokio::test]
    async fn permissions_enforced() {
        let (store, owner) = setup().await;
        let manager = actor_with(&store, &owner, &[AccessRole::Manager]).await;
        assert!(matches!(
            create_job_role(&store, &manager, sample("Cashier")).await,
            Err(Error::Forbidden(_))
        ));
        let r = create_job_role(&store, &owner, sample("Cashier"))
            .await
            .unwrap();
        assert!(matches!(
            update_job_role(&store, &manager, r.id, rename("Till")).await,
            Err(Error::Forbidden(_))
        ));
        assert!(get_job_role(&store, &manager, r.id).await.is_ok());
        assert_eq!(
            list_job_roles(&store, &manager, false).await.unwrap().len(),
            1
        );
    }

    #[tokio::test]
    async fn other_organizations_are_invisible() {
        let (store, owner) = setup().await;
        let r = create_job_role(&store, &owner, sample("Cashier"))
            .await
            .unwrap();
        let other = Actor {
            organization_id: new_id(),
            ..owner.clone()
        };
        assert!(matches!(
            get_job_role(&store, &other, r.id).await,
            Err(Error::NotFound(_))
        ));
        assert!(matches!(
            update_job_role(&store, &other, r.id, rename("Till")).await,
            Err(Error::NotFound(_))
        ));
        assert!(
            list_job_roles(&store, &other, true)
                .await
                .unwrap()
                .is_empty()
        );
        // The same name is free in a real second organization.
        let second = crate::testing::bootstrap(&store).await;
        let second_owner = crate::users::authenticate(&store, &second.token)
            .await
            .unwrap();
        assert_ne!(second_owner.organization_id, owner.organization_id);
        assert!(
            create_job_role(&store, &second_owner, sample("Cashier"))
                .await
                .is_ok()
        );
    }

    #[tokio::test]
    async fn list_hides_inactive_by_default() {
        let (store, owner) = setup().await;
        create_job_role(&store, &owner, sample("Cashier"))
            .await
            .unwrap();
        let gone = create_job_role(&store, &owner, sample("Driver"))
            .await
            .unwrap();
        update_job_role(
            &store,
            &owner,
            gone.id,
            UpdateJobRole {
                active: Some(false),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let visible = list_job_roles(&store, &owner, false).await.unwrap();
        assert_eq!(
            visible.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
            ["Cashier"]
        );
        assert_eq!(list_job_roles(&store, &owner, true).await.unwrap().len(), 2);
    }

    #[tokio::test]
    async fn per_unit_and_commission_bases_store_and_read_back() {
        let (store, owner) = setup().await;
        for (i, basis) in [PayBasis::PerUnit, PayBasis::Commission]
            .into_iter()
            .enumerate()
        {
            let made = create_job_role(
                &store,
                &owner,
                NewJobRole {
                    default_pay_basis: basis,
                    ..sample(&format!("Basis {i}"))
                },
            )
            .await
            .unwrap();
            assert_eq!(made.default_pay_basis, basis);
            let read = get_job_role(&store, &owner, made.id).await.unwrap();
            assert_eq!(read.default_pay_basis, basis);
        }
    }

    /// Migration 0041 rebuilds `job_roles`. Run the migrations up to 0040, put a role and a
    /// child row that references it into a database, then apply 0041: the role and the
    /// reference must survive, and the widened CHECK must accept the new bases.
    #[tokio::test]
    async fn migration_0041_keeps_rows_and_child_references() {
        use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
        use std::borrow::Cow;
        use std::str::FromStr;

        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                SqliteConnectOptions::from_str("sqlite::memory:")
                    .unwrap()
                    .foreign_keys(true),
            )
            .await
            .unwrap();
        let full = sqlx::migrate!("./migrations");
        let mut upto_0040 = sqlx::migrate!("./migrations");
        upto_0040.migrations = Cow::Owned(
            full.migrations
                .iter()
                .filter(|m| m.version < 41)
                .cloned()
                .collect(),
        );
        upto_0040.run(&pool).await.unwrap();

        let (org, role, child) = (new_id(), new_id(), new_id());
        let t = "2026-01-01T00:00:00Z";
        sqlx::query("INSERT INTO organizations (id, name, created_at) VALUES (?, 'Org', ?)")
            .bind(org)
            .bind(t)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO job_roles (id, organization_id, name, default_pay_basis, eligibility, \
             active, created_at, updated_at) VALUES (?, ?, 'Cashier', 'hourly', 'both', 1, ?, ?)",
        )
        .bind(role)
        .bind(org)
        .bind(t)
        .bind(t)
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "CREATE TABLE probe_child (id BLOB PRIMARY KEY, role_id BLOB REFERENCES job_roles(id))",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO probe_child (id, role_id) VALUES (?, ?)")
            .bind(child)
            .bind(role)
            .execute(&pool)
            .await
            .unwrap();

        full.run(&pool).await.unwrap();

        let basis: String =
            sqlx::query_scalar("SELECT default_pay_basis FROM job_roles WHERE id = ?")
                .bind(role)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(basis, "hourly");
        let child_role: Uuid = sqlx::query_scalar("SELECT role_id FROM probe_child WHERE id = ?")
            .bind(child)
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(child_role, role);
        let fk_target: String =
            sqlx::query_scalar("SELECT \"table\" FROM pragma_foreign_key_list('probe_child')")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(fk_target, "job_roles");
        let violations = sqlx::query("PRAGMA foreign_key_check")
            .fetch_all(&pool)
            .await
            .unwrap();
        assert!(violations.is_empty());
        for new_basis in ["per_unit", "commission"] {
            sqlx::query(
                "INSERT INTO job_roles (id, organization_id, name, default_pay_basis, eligibility, \
                 active, created_at, updated_at) VALUES (?, ?, ?, ?, 'both', 1, ?, ?)",
            )
            .bind(new_id())
            .bind(org)
            .bind(format!("Role {new_basis}"))
            .bind(new_basis)
            .bind(t)
            .bind(t)
            .execute(&pool)
            .await
            .unwrap();
        }
    }
}
