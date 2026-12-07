//! Departments (WP-102). Follows the reference slice in `organization.rs`.
//! Storage-dependent rules (parent exists, sibling names, cycles, active children) run inside the
//! write transaction, so they see the same data the write sees. No hard deletes: use `active`.
use std::collections::HashMap;

use chrono::{DateTime, Utc};
use hrms_core::auth::{Actor, Permission};
use hrms_core::departments::*;
use hrms_core::ids::new_id;
use hrms_core::{Error, FieldError, Result};
use uuid::Uuid;

use crate::Store;
use crate::audit;
use crate::db::{db_err, now};

const DEPARTMENT: &str = "department";

#[derive(sqlx::FromRow)]
struct DepartmentRow {
    id: Uuid,
    organization_id: Uuid,
    name: String,
    code: Option<String>,
    parent_id: Option<Uuid>,
    active: bool,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl From<DepartmentRow> for Department {
    fn from(r: DepartmentRow) -> Self {
        Department {
            id: r.id,
            organization_id: r.organization_id,
            name: r.name,
            code: r.code,
            parent_id: r.parent_id,
            active: r.active,
            created_at: r.created_at,
            updated_at: r.updated_at,
        }
    }
}

const DEPT_COLS: &str =
    "id, organization_id, name, code, parent_id, active, created_at, updated_at";

fn field_error(field: &str, message: &str) -> Error {
    Error::Validation(vec![FieldError::new(field, message)])
}

/// Loads one department in the caller's organization. Works on a pool or a transaction.
async fn fetch<'e, E>(exec: E, org: Uuid, id: Uuid) -> Result<Option<Department>>
where
    E: sqlx::Executor<'e, Database = sqlx::Sqlite>,
{
    let row = sqlx::query_as::<_, DepartmentRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {DEPT_COLS} FROM departments WHERE organization_id = ? AND id = ?"
    )))
    .bind(org)
    .bind(id)
    .fetch_optional(exec)
    .await
    .map_err(db_err)?;
    Ok(row.map(Into::into))
}

/// The parent must exist in the same organization. Returns the parent.
async fn require_parent(
    conn: &mut sqlx::sqlite::SqliteConnection,
    org: Uuid,
    parent_id: Uuid,
) -> Result<Department> {
    fetch(&mut *conn, org, parent_id)
        .await?
        .ok_or_else(|| field_error("parent_id", "does not exist"))
}

/// An active department may only sit under an active parent (WP-113).
fn check_parent_active(parent: &Department) -> Result<()> {
    if parent.active {
        Ok(())
    } else {
        Err(field_error("parent_id", "parent is inactive"))
    }
}

/// True when another department under the same parent already has this name, compared with Rust's
/// `to_lowercase` (Unicode-aware). `except` is the department being updated.
async fn sibling_name_taken(
    conn: &mut sqlx::sqlite::SqliteConnection,
    org: Uuid,
    parent_id: Option<Uuid>,
    name: &str,
    except: Option<Uuid>,
) -> Result<bool> {
    let rows = sqlx::query_as::<_, (Uuid, String)>(
        "SELECT id, name FROM departments WHERE organization_id = ? AND parent_id IS ?",
    )
    .bind(org)
    .bind(parent_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;
    let wanted = name.to_lowercase();
    Ok(rows
        .iter()
        .any(|(id, n)| Some(*id) != except && n.to_lowercase() == wanted))
}

/// True when another department in the organization already has this code, ignoring case.
async fn code_taken(
    conn: &mut sqlx::sqlite::SqliteConnection,
    org: Uuid,
    code: &str,
    except: Option<Uuid>,
) -> Result<bool> {
    let rows = sqlx::query_as::<_, (Uuid, String)>(
        "SELECT id, code FROM departments WHERE organization_id = ? AND code IS NOT NULL",
    )
    .bind(org)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;
    let wanted = code.to_lowercase();
    Ok(rows
        .iter()
        .any(|(id, c)| Some(*id) != except && c.to_lowercase() == wanted))
}

async fn active_child_count(
    conn: &mut sqlx::sqlite::SqliteConnection,
    org: Uuid,
    id: Uuid,
) -> Result<i64> {
    let (count,): (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM departments WHERE organization_id = ? AND parent_id = ? AND active = 1",
    )
    .bind(org)
    .bind(id)
    .fetch_one(&mut *conn)
    .await
    .map_err(db_err)?;
    Ok(count)
}

/// Every department's parent in the organization, for cycle detection.
async fn parent_map(
    conn: &mut sqlx::sqlite::SqliteConnection,
    org: Uuid,
) -> Result<HashMap<Uuid, Option<Uuid>>> {
    let rows = sqlx::query_as::<_, (Uuid, Option<Uuid>)>(
        "SELECT id, parent_id FROM departments WHERE organization_id = ?",
    )
    .bind(org)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;
    Ok(rows.into_iter().collect())
}

pub async fn create_department(
    store: &Store,
    actor: &Actor,
    input: NewDepartment,
) -> Result<Department> {
    actor.require(Permission::OrgWrite)?;
    validate_new_department(&input)?;
    let name = input.name.trim().to_string();
    let t = now();
    let d = Department {
        id: new_id(),
        organization_id: actor.organization_id,
        name,
        code: input.code,
        parent_id: input.parent_id,
        active: true,
        created_at: t,
        updated_at: t,
    };
    let mut tx = store.begin().await?;
    if let Some(parent_id) = d.parent_id {
        let parent = require_parent(&mut tx, d.organization_id, parent_id).await?;
        check_parent_active(&parent)?;
    }
    if sibling_name_taken(&mut tx, d.organization_id, d.parent_id, &d.name, None).await? {
        return Err(Error::Conflict("name already in use".into()));
    }
    if let Some(code) = &d.code
        && code_taken(&mut tx, d.organization_id, code, None).await?
    {
        return Err(Error::Conflict("code already in use".into()));
    }
    sqlx::query(
        "INSERT INTO departments (id, organization_id, name, code, parent_id, active, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(d.id)
    .bind(d.organization_id)
    .bind(&d.name)
    .bind(&d.code)
    .bind(d.parent_id)
    .bind(d.active)
    .bind(d.created_at)
    .bind(d.updated_at)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    audit::record(
        &mut tx,
        actor,
        "create",
        DEPARTMENT,
        d.id,
        None::<&()>,
        Some(&d),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(d)
}

pub async fn get_department(store: &Store, actor: &Actor, id: Uuid) -> Result<Department> {
    actor.require(Permission::OrgRead)?;
    fetch(&store.pool, actor.organization_id, id)
        .await?
        .ok_or(Error::NotFound(DEPARTMENT))
}

/// Lists departments by name. Inactive ones are included only when `include_inactive` is true.
pub async fn list_departments(
    store: &Store,
    actor: &Actor,
    include_inactive: bool,
) -> Result<Vec<Department>> {
    actor.require(Permission::OrgRead)?;
    let rows = sqlx::query_as::<_, DepartmentRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {DEPT_COLS} FROM departments WHERE organization_id = ? AND (? OR active = 1) ORDER BY name"
    )))
    .bind(actor.organization_id)
    .bind(include_inactive)
    .fetch_all(&store.pool)
    .await
    .map_err(db_err)?;
    Ok(rows.into_iter().map(Into::into).collect())
}

pub async fn update_department(
    store: &Store,
    actor: &Actor,
    id: Uuid,
    input: UpdateDepartment,
) -> Result<Department> {
    actor.require(Permission::OrgWrite)?;
    validate_update_department(&input)?;
    let org = actor.organization_id;
    let mut tx = store.begin().await?;
    let before = fetch(&mut *tx, org, id)
        .await?
        .ok_or(Error::NotFound(DEPARTMENT))?;
    let mut after = before.clone();
    if let Some(name) = input.name {
        after.name = name.trim().to_string();
    }
    if let Some(code) = input.code {
        // `null` clears the code (WP-113).
        after.code = code;
    }
    if let Some(parent_id) = input.parent_id {
        after.parent_id = parent_id;
    }
    if let Some(active) = input.active {
        after.active = active;
    }
    if let Some(Some(new_parent)) = input.parent_id {
        require_parent(&mut tx, org, new_parent).await?;
        let parents = parent_map(&mut tx, org).await?;
        if would_create_cycle(id, new_parent, |x| parents.get(&x).copied().flatten()) {
            return Err(field_error("parent_id", "would create a cycle"));
        }
    }
    // Becoming active, or moving, under an inactive parent is rejected (WP-113).
    if after.active
        && (after.active != before.active || after.parent_id != before.parent_id)
        && let Some(parent_id) = after.parent_id
    {
        let parent = require_parent(&mut tx, org, parent_id).await?;
        check_parent_active(&parent)?;
    }
    if input.active == Some(false) && active_child_count(&mut tx, org, id).await? > 0 {
        return Err(field_error("active", "has active sub-departments"));
    }
    if (after.name != before.name || after.parent_id != before.parent_id)
        && sibling_name_taken(&mut tx, org, after.parent_id, &after.name, Some(id)).await?
    {
        return Err(Error::Conflict("name already in use".into()));
    }
    if let Some(code) = &after.code
        && after.code != before.code
        && code_taken(&mut tx, org, code, Some(id)).await?
    {
        return Err(Error::Conflict("code already in use".into()));
    }
    after.updated_at = now();
    sqlx::query(
        "UPDATE departments SET name = ?, code = ?, parent_id = ?, active = ?, updated_at = ?
         WHERE organization_id = ? AND id = ?",
    )
    .bind(&after.name)
    .bind(&after.code)
    .bind(after.parent_id)
    .bind(after.active)
    .bind(after.updated_at)
    .bind(org)
    .bind(id)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    audit::record(
        &mut tx,
        actor,
        "update",
        DEPARTMENT,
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
    use crate::users::{NewUser, authenticate, init_organization};
    use hrms_core::auth::AccessRole;

    fn new(name: &str, parent_id: Option<Uuid>) -> NewDepartment {
        NewDepartment {
            name: name.into(),
            code: None,
            parent_id,
        }
    }

    /// The validation field names in an error, or a panic if it is not a validation error.
    fn fields(e: Error) -> Vec<String> {
        let Error::Validation(errs) = e else {
            panic!("expected validation error, got {e:?}")
        };
        errs.into_iter().map(|f| f.field).collect()
    }

    #[tokio::test]
    async fn create_get_list_update_with_audit() {
        let (store, owner) = setup().await;
        let root = create_department(
            &store,
            &owner,
            NewDepartment {
                name: "Operations".into(),
                code: Some("OPS".into()),
                parent_id: None,
            },
        )
        .await
        .unwrap();
        let child = create_department(&store, &owner, new("Field", Some(root.id)))
            .await
            .unwrap();
        assert_eq!(
            get_department(&store, &owner, child.id).await.unwrap(),
            child
        );
        assert_eq!(
            list_departments(&store, &owner, false)
                .await
                .unwrap()
                .iter()
                .map(|d| d.name.as_str())
                .collect::<Vec<_>>(),
            ["Field", "Operations"]
        );

        let u = update_department(
            &store,
            &owner,
            root.id,
            UpdateDepartment {
                name: Some("  Ops HQ ".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(u.name, "Ops HQ");
        assert_eq!(u.code.as_deref(), Some("OPS"));

        let log = audit_list(
            &store,
            &owner,
            &AuditQuery {
                entity_id: Some(root.id),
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
    async fn sibling_names_are_unique_case_insensitively() {
        let (store, owner) = setup().await;
        let root = create_department(&store, &owner, new("Sales", None))
            .await
            .unwrap();
        // Same name, same (root) parent, different case: conflict.
        assert!(matches!(
            create_department(&store, &owner, new("SALES", None)).await,
            Err(Error::Conflict(_))
        ));
        // Same name under a different parent is fine.
        create_department(&store, &owner, new("Sales", Some(root.id)))
            .await
            .unwrap();
        // Renaming a sibling onto an existing sibling name is a conflict too.
        let other = create_department(&store, &owner, new("Support", None))
            .await
            .unwrap();
        assert!(matches!(
            update_department(
                &store,
                &owner,
                other.id,
                UpdateDepartment {
                    name: Some("sales".into()),
                    ..Default::default()
                },
            )
            .await,
            Err(Error::Conflict(_))
        ));
        // Keeping your own name on update is not a conflict.
        update_department(
            &store,
            &owner,
            root.id,
            UpdateDepartment {
                name: Some("Sales".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn codes_are_unique_per_organization() {
        let (store, owner) = setup().await;
        let code = |c: &str| NewDepartment {
            name: format!("Dept {c}"),
            code: Some(c.into()),
            parent_id: None,
        };
        create_department(&store, &owner, code("FIN"))
            .await
            .unwrap();
        assert!(matches!(
            create_department(&store, &owner, code("FIN")).await,
            Err(Error::Conflict(_))
        ));
    }

    #[tokio::test]
    async fn parent_must_exist_in_same_organization() {
        let (store, owner) = setup().await;
        assert_eq!(
            fields(
                create_department(&store, &owner, new("Orphan", Some(Uuid::now_v7())))
                    .await
                    .unwrap_err()
            ),
            ["parent_id"]
        );

        // A department in another organization cannot be a parent, and is invisible.
        let other_boot = init_organization(
            &store,
            "Other Org",
            NewUser {
                email: "owner@other.dev".into(),
                display_name: "Other".into(),
                password: None,
                roles: vec![],
                worker_id: None,
            },
        )
        .await
        .unwrap();
        let other = authenticate(&store, &other_boot.token).await.unwrap();
        let theirs = create_department(&store, &other, new("Theirs", None))
            .await
            .unwrap();
        assert_eq!(
            fields(
                create_department(&store, &owner, new("Mine", Some(theirs.id)))
                    .await
                    .unwrap_err()
            ),
            ["parent_id"]
        );
        assert!(matches!(
            get_department(&store, &owner, theirs.id).await,
            Err(Error::NotFound(_))
        ));
        assert!(
            list_departments(&store, &owner, true)
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn reparenting_cannot_create_a_cycle() {
        let (store, owner) = setup().await;
        let root = create_department(&store, &owner, new("Root", None))
            .await
            .unwrap();
        let mid = create_department(&store, &owner, new("Mid", Some(root.id)))
            .await
            .unwrap();
        let leaf = create_department(&store, &owner, new("Leaf", Some(mid.id)))
            .await
            .unwrap();
        let reparent = |parent: Uuid| UpdateDepartment {
            parent_id: Some(Some(parent)),
            ..Default::default()
        };
        // Self.
        assert_eq!(
            fields(
                update_department(&store, &owner, root.id, reparent(root.id))
                    .await
                    .unwrap_err()
            ),
            ["parent_id"]
        );
        // Deep: the root cannot move under its own grandchild.
        let err = update_department(&store, &owner, root.id, reparent(leaf.id))
            .await
            .unwrap_err();
        assert_eq!(fields(err), ["parent_id"]);
        // Moving the leaf directly under the root is fine.
        let moved = update_department(&store, &owner, leaf.id, reparent(root.id))
            .await
            .unwrap();
        assert_eq!(moved.parent_id, Some(root.id));
        // Detaching to a root is fine.
        let detached = update_department(
            &store,
            &owner,
            mid.id,
            UpdateDepartment {
                parent_id: Some(None),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(detached.parent_id, None);
    }

    #[tokio::test]
    async fn cannot_deactivate_parent_with_active_child() {
        let (store, owner) = setup().await;
        let root = create_department(&store, &owner, new("Root", None))
            .await
            .unwrap();
        let child = create_department(&store, &owner, new("Child", Some(root.id)))
            .await
            .unwrap();
        let deactivate = || UpdateDepartment {
            active: Some(false),
            ..Default::default()
        };
        assert_eq!(
            fields(
                update_department(&store, &owner, root.id, deactivate())
                    .await
                    .unwrap_err()
            ),
            ["active"]
        );
        update_department(&store, &owner, child.id, deactivate())
            .await
            .unwrap();
        let root_off = update_department(&store, &owner, root.id, deactivate())
            .await
            .unwrap();
        assert!(!root_off.active);

        // Inactive departments are hidden by default and shown on request.
        assert!(
            list_departments(&store, &owner, false)
                .await
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            list_departments(&store, &owner, true).await.unwrap().len(),
            2
        );
    }

    #[tokio::test]
    async fn null_clears_code_and_parent() {
        let (store, owner) = setup().await;
        let root = create_department(
            &store,
            &owner,
            NewDepartment {
                name: "Root".into(),
                code: Some("ROOT".into()),
                parent_id: None,
            },
        )
        .await
        .unwrap();
        let child = create_department(&store, &owner, new("Child", Some(root.id)))
            .await
            .unwrap();
        let cleared = update_department(
            &store,
            &owner,
            child.id,
            UpdateDepartment {
                code: Some(None),
                parent_id: Some(None),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(cleared.code, None);
        assert_eq!(cleared.parent_id, None);
        // Absent leaves the root's code alone.
        let root = update_department(&store, &owner, root.id, UpdateDepartment::default())
            .await
            .unwrap();
        assert_eq!(root.code.as_deref(), Some("ROOT"));
    }

    #[tokio::test]
    async fn active_department_cannot_sit_under_inactive_parent() {
        let (store, owner) = setup().await;
        let root = create_department(&store, &owner, new("Root", None))
            .await
            .unwrap();
        let child = create_department(&store, &owner, new("Child", Some(root.id)))
            .await
            .unwrap();
        let set_active = |active: bool| UpdateDepartment {
            active: Some(active),
            ..Default::default()
        };
        // Deactivate the child, then the parent, which has no active children left.
        update_department(&store, &owner, child.id, set_active(false))
            .await
            .unwrap();
        update_department(&store, &owner, root.id, set_active(false))
            .await
            .unwrap();
        // Reactivating under the inactive parent is rejected.
        assert_eq!(
            fields(
                update_department(&store, &owner, child.id, set_active(true))
                    .await
                    .unwrap_err()
            ),
            ["parent_id"]
        );
        // Creating an active department under it is rejected too.
        assert_eq!(
            fields(
                create_department(&store, &owner, new("Late", Some(root.id)))
                    .await
                    .unwrap_err()
            ),
            ["parent_id"]
        );
        // Renaming an inactive department under an inactive parent is allowed: only activating or moving is checked.
        update_department(
            &store,
            &owner,
            child.id,
            UpdateDepartment {
                name: Some("Child Renamed".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn managers_can_read_but_not_write() {
        let (store, owner) = setup().await;
        let manager = actor_with(&store, &owner, &[AccessRole::Manager]).await;
        assert!(matches!(
            create_department(&store, &manager, new("Nope", None)).await,
            Err(Error::Forbidden(_))
        ));
        let d = create_department(&store, &owner, new("Yes", None))
            .await
            .unwrap();
        assert!(matches!(
            update_department(
                &store,
                &manager,
                d.id,
                UpdateDepartment {
                    name: Some("Changed".into()),
                    ..Default::default()
                },
            )
            .await,
            Err(Error::Forbidden(_))
        ));
        assert!(get_department(&store, &manager, d.id).await.is_ok());
        assert_eq!(
            list_departments(&store, &manager, false)
                .await
                .unwrap()
                .len(),
            1
        );
    }

    #[tokio::test]
    async fn other_organizations_are_invisible() {
        let (store, owner) = setup().await;
        let d = create_department(&store, &owner, new("Ops", None))
            .await
            .unwrap();
        let other = Actor {
            organization_id: new_id(),
            ..owner.clone()
        };
        assert!(matches!(
            get_department(&store, &other, d.id).await,
            Err(Error::NotFound(_))
        ));
        assert!(
            list_departments(&store, &other, true)
                .await
                .unwrap()
                .is_empty()
        );
    }
}
