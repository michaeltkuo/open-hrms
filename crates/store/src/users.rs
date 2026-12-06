//! Organizations, users, access roles and API tokens (PRD PLT-1).
//!
//! Tokens look like `hrms_<64 hex chars>`. Only a SHA-256 hash is stored.
//! A token has an actor type: `user` (web sign-in) or `agent` (MCP / automation),
//! so the audit log can tell people and agents apart.
use argon2::Argon2;
use argon2::password_hash::phc::PasswordHash;
use argon2::password_hash::{PasswordHasher, PasswordVerifier};
use chrono::{DateTime, Utc};
use hrms_core::auth::{AccessRole, Actor, ActorType, Permission};
use hrms_core::ids::new_id;
use hrms_core::validate::{Validator, looks_like_email};
use hrms_core::{Error, Result};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::Store;
use crate::audit;
use crate::db::{db_err, now};

#[derive(Debug, Clone, Serialize)]
pub struct User {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub email: String,
    pub display_name: String,
    pub worker_id: Option<Uuid>,
    pub roles: Vec<AccessRole>,
    pub active: bool,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct NewUser {
    pub email: String,
    pub display_name: String,
    pub password: Option<String>,
    pub roles: Vec<AccessRole>,
    pub worker_id: Option<Uuid>,
}

/// Result of `init_organization`: the new org, its owner and an owner token.
#[derive(Debug, Clone, Serialize)]
pub struct Bootstrap {
    pub organization_id: Uuid,
    pub owner: User,
    pub token: String,
}

#[derive(sqlx::FromRow)]
struct UserRow {
    id: Uuid,
    organization_id: Uuid,
    email: String,
    display_name: String,
    worker_id: Option<Uuid>,
    active: bool,
    created_at: DateTime<Utc>,
}

fn hash_token(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

fn generate_token() -> String {
    let mut bytes = [0u8; 32];
    rand::rng().fill_bytes(&mut bytes);
    format!("hrms_{}", hex::encode(bytes))
}

fn hash_password(pw: &str) -> Result<String> {
    let mut salt = [0u8; 16];
    rand::rng().fill_bytes(&mut salt);
    Ok(Argon2::default()
        .hash_password_with_salt(pw.as_bytes(), &salt)
        .map_err(Error::internal)?
        .to_string())
}

fn validate_new_user(input: &NewUser) -> Result<()> {
    let mut v = Validator::new();
    v.check(
        looks_like_email(&input.email),
        "email",
        "must be an email address",
    );
    v.required("display_name", &input.display_name, 200);
    if let Some(pw) = &input.password {
        v.check(
            pw.chars().count() >= 10,
            "password",
            "must be at least 10 characters",
        );
    }
    v.check(
        !input.roles.is_empty(),
        "roles",
        "at least one role is required",
    );
    v.finish()
}

async fn load_roles(store: &Store, user_id: Uuid) -> Result<Vec<AccessRole>> {
    let rows: Vec<(String,)> =
        sqlx::query_as("SELECT role FROM user_roles WHERE user_id = ? ORDER BY role")
            .bind(user_id)
            .fetch_all(&store.pool)
            .await
            .map_err(db_err)?;
    Ok(rows
        .into_iter()
        .filter_map(|(r,)| AccessRole::parse(&r))
        .collect())
}

async fn to_user(store: &Store, row: UserRow) -> Result<User> {
    let roles = load_roles(store, row.id).await?;
    Ok(User {
        id: row.id,
        organization_id: row.organization_id,
        email: row.email,
        display_name: row.display_name,
        worker_id: row.worker_id,
        roles,
        active: row.active,
        created_at: row.created_at,
    })
}

/// First-run setup: creates an organization, its owner user and an owner token.
/// Not permission-checked; only the CLI `init` command calls it.
pub async fn init_organization(store: &Store, org_name: &str, owner: NewUser) -> Result<Bootstrap> {
    let mut v = Validator::new();
    v.required("organization_name", org_name, 200);
    v.finish()?;
    let org_id = new_id();
    sqlx::query("INSERT INTO organizations (id, name, created_at) VALUES (?, ?, ?)")
        .bind(org_id)
        .bind(org_name.trim())
        .bind(now())
        .execute(&store.pool)
        .await
        .map_err(db_err)?;
    let system = Actor::system(org_id);
    let owner = create_user(
        store,
        &system,
        NewUser {
            roles: vec![AccessRole::Owner],
            ..owner
        },
    )
    .await?;
    let token = create_token(
        store,
        &Actor {
            user_id: owner.id,
            ..system
        },
        owner.id,
        "cli",
        ActorType::User,
    )
    .await?;
    Ok(Bootstrap {
        organization_id: org_id,
        owner,
        token,
    })
}

pub async fn create_user(store: &Store, actor: &Actor, input: NewUser) -> Result<User> {
    actor.require(Permission::UsersManage)?;
    validate_new_user(&input)?;
    let password_hash = input.password.as_deref().map(hash_password).transpose()?;
    let id = new_id();
    let mut tx = store.begin().await?;
    sqlx::query(
        "INSERT INTO users (id, organization_id, email, display_name, password_hash, worker_id, active, created_at)
         VALUES (?, ?, ?, ?, ?, ?, 1, ?)",
    )
    .bind(id)
    .bind(actor.organization_id)
    .bind(input.email.trim().to_lowercase())
    .bind(input.display_name.trim())
    .bind(password_hash)
    .bind(input.worker_id)
    .bind(now())
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    for role in &input.roles {
        sqlx::query("INSERT OR IGNORE INTO user_roles (user_id, role) VALUES (?, ?)")
            .bind(id)
            .bind(role.as_str())
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
    }
    let audit_view = serde_json::json!({ "email": input.email, "display_name": input.display_name, "roles": input.roles });
    audit::record(
        &mut tx,
        actor,
        "create",
        "user",
        id,
        None::<&()>,
        Some(&audit_view),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    get_user(store, actor.organization_id, id).await
}

pub async fn get_user(store: &Store, organization_id: Uuid, id: Uuid) -> Result<User> {
    let row = sqlx::query_as::<_, UserRow>(
        "SELECT id, organization_id, email, display_name, worker_id, active, created_at FROM users WHERE organization_id = ? AND id = ?",
    )
    .bind(organization_id)
    .bind(id)
    .fetch_optional(&store.pool)
    .await
    .map_err(db_err)?
    .ok_or(Error::NotFound("user"))?;
    to_user(store, row).await
}

pub async fn list_users(store: &Store, actor: &Actor) -> Result<Vec<User>> {
    actor.require(Permission::UsersManage)?;
    let rows = sqlx::query_as::<_, UserRow>(
        "SELECT id, organization_id, email, display_name, worker_id, active, created_at FROM users WHERE organization_id = ? ORDER BY email",
    )
    .bind(actor.organization_id)
    .fetch_all(&store.pool)
    .await
    .map_err(db_err)?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        out.push(to_user(store, r).await?);
    }
    Ok(out)
}

/// Creates a token for `user_id`. Users may create tokens for themselves; managing
/// other users' tokens needs `UsersManage`. Returns the plaintext token once.
pub async fn create_token(
    store: &Store,
    actor: &Actor,
    user_id: Uuid,
    name: &str,
    actor_type: ActorType,
) -> Result<String> {
    if actor.user_id != user_id {
        actor.require(Permission::UsersManage)?;
    }
    if actor_type == ActorType::System {
        return Err(Error::Validation(vec![hrms_core::FieldError::new(
            "actor_type",
            "must be user or agent",
        )]));
    }
    get_user(store, actor.organization_id, user_id).await?;
    let token = generate_token();
    let id = new_id();
    let mut tx = store.begin().await?;
    sqlx::query("INSERT INTO api_tokens (id, user_id, name, token_hash, actor_type, created_at) VALUES (?, ?, ?, ?, ?, ?)")
        .bind(id)
        .bind(user_id)
        .bind(name)
        .bind(hash_token(&token))
        .bind(actor_type.as_str())
        .bind(now())
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
    let view = serde_json::json!({ "user_id": user_id, "name": name, "actor_type": actor_type });
    audit::record(
        &mut tx,
        actor,
        "create",
        "api_token",
        id,
        None::<&()>,
        Some(&view),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(token)
}

/// Resolves a bearer token to an `Actor`. Fails with `Unauthorized`.
pub async fn authenticate(store: &Store, token: &str) -> Result<Actor> {
    let row: Option<(Uuid, Uuid, String, Option<Uuid>)> = sqlx::query_as(
        "SELECT u.id, u.organization_id, t.actor_type, u.worker_id
         FROM api_tokens t JOIN users u ON u.id = t.user_id
         WHERE t.token_hash = ? AND t.revoked_at IS NULL AND u.active = 1",
    )
    .bind(hash_token(token))
    .fetch_optional(&store.pool)
    .await
    .map_err(db_err)?;
    let (user_id, organization_id, actor_type, worker_id) = row.ok_or(Error::Unauthorized)?;
    let roles = load_roles(store, user_id).await?;
    let actor_type = if actor_type == "agent" {
        ActorType::Agent
    } else {
        ActorType::User
    };
    Ok(Actor {
        user_id,
        organization_id,
        actor_type,
        roles,
        worker_id,
    })
}

/// Email + password sign-in. Returns a new `user` token.
/// v0.1 is single-organization per database, so email alone identifies the user.
pub async fn login(store: &Store, email: &str, password: &str) -> Result<String> {
    let row: Option<(Uuid, Uuid, Option<String>)> = sqlx::query_as(
        "SELECT id, organization_id, password_hash FROM users WHERE email = ? AND active = 1 LIMIT 1",
    )
    .bind(email.trim().to_lowercase())
    .fetch_optional(&store.pool)
    .await
    .map_err(db_err)?;
    let Some((user_id, org_id, Some(hash))) = row else {
        return Err(Error::Unauthorized);
    };
    let parsed = PasswordHash::new(&hash).map_err(Error::internal)?;
    Argon2::default()
        .verify_password(password.as_bytes(), &parsed)
        .map_err(|_| Error::Unauthorized)?;
    let roles = load_roles(store, user_id).await?;
    let actor = Actor {
        user_id,
        organization_id: org_id,
        actor_type: ActorType::User,
        roles,
        worker_id: None,
    };
    create_token(store, &actor, user_id, "session", ActorType::User).await
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Password hashes written by argon2 0.5 (v0.1.0) must still verify.
    #[test]
    fn verifies_hashes_from_earlier_versions() {
        let old = "$argon2id$v=19$m=19456,t=2,p=1$BdPfGKdOZ2k2xOUpp6gyow$Q94hQ007ftUl86C2pV1m1HDhlw/rg1ssvo9ZFVTSSV4";
        let parsed = PasswordHash::new(old).unwrap();
        let argon = Argon2::default();
        assert!(
            argon
                .verify_password(b"correct horse battery staple", &parsed)
                .is_ok()
        );
        assert!(argon.verify_password(b"wrong", &parsed).is_err());
        // New hashes keep the same PHC format and parameters.
        let new = hash_password("correct horse battery staple").unwrap();
        assert!(new.starts_with("$argon2id$v=19$m=19456,t=2,p=1$"));
    }

    #[tokio::test]
    async fn bootstrap_login_and_authenticate() {
        let store = Store::memory().await.unwrap();
        let b = init_organization(
            &store,
            "Studio",
            NewUser {
                email: "Owner@Example.com".into(),
                display_name: "Owner".into(),
                password: Some("correct horse battery".into()),
                roles: vec![],
                worker_id: None,
            },
        )
        .await
        .unwrap();
        let actor = authenticate(&store, &b.token).await.unwrap();
        assert_eq!(actor.roles, vec![AccessRole::Owner]);
        assert!(
            login(&store, "owner@example.com", "wrong password!")
                .await
                .is_err()
        );
        let t = login(&store, "owner@example.com", "correct horse battery")
            .await
            .unwrap();
        assert_eq!(authenticate(&store, &t).await.unwrap().user_id, b.owner.id);
        assert!(matches!(
            authenticate(&store, "hrms_nope").await,
            Err(Error::Unauthorized)
        ));
    }

    #[tokio::test]
    async fn agent_tokens_are_marked() {
        let store = Store::memory().await.unwrap();
        let b = crate::testing::bootstrap(&store).await;
        let owner = authenticate(&store, &b.token).await.unwrap();
        let t = create_token(&store, &owner, owner.user_id, "claude", ActorType::Agent)
            .await
            .unwrap();
        assert_eq!(
            authenticate(&store, &t).await.unwrap().actor_type,
            ActorType::Agent
        );
    }
}
