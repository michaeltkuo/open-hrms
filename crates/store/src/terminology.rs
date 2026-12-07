//! Terminology overrides and starter kits (WP-508). Reads are open to any signed-in user; writes
//! need `OrgWrite`. Installing a starter kit emits no webhook events.
//! Install calls the roles, departments and custom fields services, which open their own
//! transactions, so this module never holds one while calling them.
use hrms_core::auth::{Actor, Permission};
use hrms_core::departments::NewDepartment;
use hrms_core::roles::{NewJobRole, WorkerEligibility};
use hrms_core::terminology::*;
use hrms_core::{Error, Result};
use serde::Serialize;

use crate::Store;
use crate::audit;
use crate::custom_fields;
use crate::db::db_err;
use crate::departments;
use crate::roles;

const TERM: &str = "org_term";

/// The audit payload for one override.
#[derive(Serialize)]
struct TermForms<'a> {
    key: &'a str,
    singular: &'a str,
    plural: &'a str,
}

/// Every renamable term with the organization's overrides applied. Any signed-in user may read.
pub async fn get_terms(store: &Store, actor: &Actor) -> Result<Vec<Term>> {
    let rows = sqlx::query_as::<_, (String, String, String)>(
        "SELECT key, singular, plural FROM org_terms WHERE organization_id = ?",
    )
    .bind(actor.organization_id)
    .fetch_all(&store.pool)
    .await
    .map_err(db_err)?;
    Ok(merge_terms(&rows))
}

/// Sets the singular and plural forms of one term. Unknown keys and blank or over-long forms
/// are validation errors.
pub async fn set_term(store: &Store, actor: &Actor, key: &str, input: SetTerm) -> Result<Term> {
    actor.require(Permission::OrgWrite)?;
    validate_set_term(key, &input)?;
    let singular = input.singular.trim().to_string();
    let plural = input.plural.trim().to_string();
    let mut tx = store.begin().await?;
    let before = sqlx::query_as::<_, (String, String)>(
        "SELECT singular, plural FROM org_terms WHERE organization_id = ? AND key = ?",
    )
    .bind(actor.organization_id)
    .bind(key)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_err)?;
    sqlx::query(
        "INSERT INTO org_terms (organization_id, key, singular, plural) VALUES (?, ?, ?, ?)
         ON CONFLICT (organization_id, key) DO UPDATE SET singular = excluded.singular, plural = excluded.plural",
    )
    .bind(actor.organization_id)
    .bind(key)
    .bind(&singular)
    .bind(&plural)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    let after = TermForms {
        key,
        singular: &singular,
        plural: &plural,
    };
    let (action, before_forms) = match &before {
        Some((s, p)) => (
            "update",
            Some(TermForms {
                key,
                singular: s,
                plural: p,
            }),
        ),
        None => ("create", None),
    };
    audit::record(
        &mut tx,
        actor,
        action,
        TERM,
        actor.organization_id,
        before_forms.as_ref(),
        Some(&after),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(Term {
        key: key.to_string(),
        singular,
        plural,
        custom: true,
    })
}

/// Removes the organization's override so the default applies again. Returns the default term.
pub async fn reset_term(store: &Store, actor: &Actor, key: &str) -> Result<Term> {
    actor.require(Permission::OrgWrite)?;
    validate_term_key(key)?;
    let mut tx = store.begin().await?;
    let before = sqlx::query_as::<_, (String, String)>(
        "SELECT singular, plural FROM org_terms WHERE organization_id = ? AND key = ?",
    )
    .bind(actor.organization_id)
    .bind(key)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_err)?;
    if let Some((s, p)) = &before {
        sqlx::query("DELETE FROM org_terms WHERE organization_id = ? AND key = ?")
            .bind(actor.organization_id)
            .bind(key)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        let old = TermForms {
            key,
            singular: s,
            plural: p,
        };
        audit::record(
            &mut tx,
            actor,
            "delete",
            TERM,
            actor.organization_id,
            Some(&old),
            None::<&()>,
        )
        .await?;
    }
    tx.commit().await.map_err(db_err)?;
    let (singular, plural) = default_term(key).ok_or(Error::NotFound("term"))?;
    Ok(Term {
        key: key.to_string(),
        singular: singular.to_string(),
        plural: plural.to_string(),
        custom: false,
    })
}

/// The starter kits available to install. Static data, so no permission is needed.
pub fn list_starter_kits() -> Vec<StarterKitSummary> {
    starter_kits().iter().map(StarterKit::summary).collect()
}

/// Installs a starter kit: creates its roles, departments and custom fields (skipping any whose
/// name or key already exists) and sets its terms. Returns counts.
pub async fn install_starter_kit(
    store: &Store,
    actor: &Actor,
    key: &str,
) -> Result<StarterKitInstall> {
    actor.require(Permission::OrgWrite)?;
    let kit = find_starter_kit(key).ok_or(Error::NotFound("starter_kit"))?;
    let mut out = StarterKitInstall {
        key: kit.key.to_string(),
        roles_created: 0,
        roles_skipped: 0,
        departments_created: 0,
        departments_skipped: 0,
        custom_fields_created: 0,
        custom_fields_skipped: 0,
        terms_set: 0,
    };

    let mut role_names: Vec<String> = roles::list_job_roles(store, actor, true)
        .await?
        .into_iter()
        .map(|r| r.name.to_lowercase())
        .collect();
    for (name, basis, rate) in &kit.roles {
        if role_names.contains(&name.to_lowercase()) {
            out.roles_skipped += 1;
            continue;
        }
        roles::create_job_role(
            store,
            actor,
            NewJobRole {
                name: (*name).to_string(),
                description: None,
                default_pay_basis: *basis,
                default_rate: *rate,
                eligibility: WorkerEligibility::Both,
                workers_comp_code: None,
                eeo1_category: None,
                flsa_exempt_eligible: None,
            },
        )
        .await?;
        role_names.push(name.to_lowercase());
        out.roles_created += 1;
    }

    let mut dept_names: Vec<String> = departments::list_departments(store, actor, true)
        .await?
        .into_iter()
        .map(|d| d.name.to_lowercase())
        .collect();
    for name in &kit.departments {
        if dept_names.contains(&name.to_lowercase()) {
            out.departments_skipped += 1;
            continue;
        }
        departments::create_department(
            store,
            actor,
            NewDepartment {
                name: (*name).to_string(),
                code: None,
                parent_id: None,
            },
        )
        .await?;
        dept_names.push(name.to_lowercase());
        out.departments_created += 1;
    }

    let mut field_keys: Vec<(String, String)> =
        custom_fields::list_custom_fields(store, actor, None, true)
            .await?
            .into_iter()
            .map(|f| (f.entity.as_str().to_string(), f.key))
            .collect();
    for field in &kit.custom_fields {
        let pair = (field.entity.as_str().to_string(), field.key.clone());
        if field_keys.contains(&pair) {
            out.custom_fields_skipped += 1;
            continue;
        }
        custom_fields::create_custom_field(store, actor, field.clone()).await?;
        field_keys.push(pair);
        out.custom_fields_created += 1;
    }

    for (term_key, singular, plural) in &kit.terms {
        set_term(
            store,
            actor,
            term_key,
            SetTerm {
                singular: (*singular).to_string(),
                plural: (*plural).to_string(),
            },
        )
        .await?;
        out.terms_set += 1;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{actor_with, bootstrap, setup};
    use crate::users::authenticate;
    use hrms_core::auth::AccessRole;

    fn set(s: &str, p: &str) -> SetTerm {
        SetTerm {
            singular: s.into(),
            plural: p.into(),
        }
    }

    #[tokio::test]
    async fn defaults_come_back_when_nothing_is_set() {
        let (store, owner) = setup().await;
        let terms = get_terms(&store, &owner).await.unwrap();
        assert_eq!(terms.len(), TERMS.len());
        assert!(terms.iter().all(|t| !t.custom));
        let event = terms.iter().find(|t| t.key == "event").unwrap();
        assert_eq!(
            (event.singular.as_str(), event.plural.as_str()),
            ("Event", "Events")
        );
    }

    #[tokio::test]
    async fn override_and_reset() {
        let (store, owner) = setup().await;
        let t = set_term(&store, &owner, "event", set(" Wedding ", "Weddings"))
            .await
            .unwrap();
        assert_eq!(t.singular, "Wedding");
        assert!(t.custom);

        let terms = get_terms(&store, &owner).await.unwrap();
        let event = terms.iter().find(|t| t.key == "event").unwrap();
        assert_eq!(event.singular, "Wedding");
        assert_eq!(event.plural, "Weddings");
        assert!(event.custom);

        // Overwriting an existing override is an update, not a second row.
        set_term(&store, &owner, "event", set("Booking", "Bookings"))
            .await
            .unwrap();
        let (count,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM org_terms WHERE key = 'event'")
            .fetch_one(&store.pool)
            .await
            .unwrap();
        assert_eq!(count, 1);

        let back = reset_term(&store, &owner, "event").await.unwrap();
        assert_eq!(back.singular, "Event");
        assert!(!back.custom);
        let terms = get_terms(&store, &owner).await.unwrap();
        assert!(terms.iter().all(|t| !t.custom));
        // Resetting a term with no override is fine.
        assert!(reset_term(&store, &owner, "event").await.is_ok());
    }

    #[tokio::test]
    async fn unknown_key_and_bad_forms_are_validation_errors() {
        let (store, owner) = setup().await;
        assert!(matches!(
            set_term(&store, &owner, "planet", set("Earth", "Earths")).await,
            Err(Error::Validation(_))
        ));
        assert!(matches!(
            reset_term(&store, &owner, "planet").await,
            Err(Error::Validation(_))
        ));
        assert!(matches!(
            set_term(&store, &owner, "event", set("", "Events")).await,
            Err(Error::Validation(_))
        ));
        assert!(matches!(
            set_term(&store, &owner, "event", set("Event", &"x".repeat(41))).await,
            Err(Error::Validation(_))
        ));
    }

    #[tokio::test]
    async fn permissions_and_other_orgs() {
        let (store, owner) = setup().await;
        let manager = actor_with(&store, &owner, &[AccessRole::Manager]).await;
        assert!(get_terms(&store, &manager).await.is_ok());
        assert!(matches!(
            set_term(&store, &manager, "event", set("Wedding", "Weddings")).await,
            Err(Error::Forbidden(_))
        ));
        assert!(matches!(
            reset_term(&store, &manager, "event").await,
            Err(Error::Forbidden(_))
        ));
        assert!(matches!(
            install_starter_kit(&store, &manager, "retail_store").await,
            Err(Error::Forbidden(_))
        ));

        set_term(&store, &owner, "event", set("Wedding", "Weddings"))
            .await
            .unwrap();
        let other = bootstrap(&store).await;
        let other_actor = authenticate(&store, &other.token).await.unwrap();
        let terms = get_terms(&store, &other_actor).await.unwrap();
        assert!(terms.iter().all(|t| !t.custom), "overrides are org-scoped");
    }

    #[tokio::test]
    async fn starter_kits_list_and_unknown_kit() {
        let kits = list_starter_kits();
        let keys: Vec<&str> = kits.iter().map(|k| k.key.as_str()).collect();
        assert_eq!(
            keys,
            ["events_studio", "retail_store", "professional_office"]
        );
        let (store, owner) = setup().await;
        assert!(matches!(
            install_starter_kit(&store, &owner, "nope").await,
            Err(Error::NotFound(_))
        ));
    }

    #[tokio::test]
    async fn install_twice_creates_then_skips() {
        let (store, owner) = setup().await;
        let first = install_starter_kit(&store, &owner, "events_studio")
            .await
            .unwrap();
        assert_eq!(first.roles_created, 4);
        assert_eq!(first.roles_skipped, 0);
        assert_eq!(first.terms_set, 1);

        let roles_now = roles::list_job_roles(&store, &owner, true).await.unwrap();
        assert_eq!(roles_now.len(), 4);
        let editor = roles_now.iter().find(|r| r.name == "Editor").unwrap();
        assert_eq!(
            editor.default_pay_basis,
            hrms_core::roles::PayBasis::ProjectFee
        );

        let second = install_starter_kit(&store, &owner, "events_studio")
            .await
            .unwrap();
        assert_eq!(second.roles_created, 0);
        assert_eq!(second.roles_skipped, 4);
        assert_eq!(
            roles::list_job_roles(&store, &owner, true)
                .await
                .unwrap()
                .len(),
            4
        );
    }

    #[tokio::test]
    async fn install_skips_roles_that_already_exist_by_name() {
        let (store, owner) = setup().await;
        roles::create_job_role(
            &store,
            &owner,
            NewJobRole {
                name: "cashier".into(),
                description: None,
                default_pay_basis: hrms_core::roles::PayBasis::Hourly,
                default_rate: None,
                eligibility: WorkerEligibility::Employees,
                workers_comp_code: None,
                eeo1_category: None,
                flsa_exempt_eligible: None,
            },
        )
        .await
        .unwrap();
        let out = install_starter_kit(&store, &owner, "retail_store")
            .await
            .unwrap();
        assert_eq!(out.roles_skipped, 1);
        assert_eq!(out.roles_created, 2);
        assert_eq!(out.terms_set, 0);
    }
}
