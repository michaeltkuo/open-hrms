//! Organizations, users, access roles and API tokens (PRD PLT-1).
//!
//! Tokens look like `hrms_<64 hex chars>`. Only a SHA-256 hash is stored.
//! A token has an actor type: `user` (web sign-in) or `agent` (MCP / automation),
//! so the audit log can tell people and agents apart.
use argon2::Argon2;
use argon2::password_hash::phc::PasswordHash;
use argon2::password_hash::{PasswordHasher, PasswordVerifier};
use chrono::{DateTime, Duration, Utc};
use hrms_core::accounts;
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
#[serde(deny_unknown_fields)]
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

/// True when any user in any organization already has this email (compared lowercase).
/// Emails are unique across organizations, so a person can sign in with one email alone.
async fn email_in_use<'e, E>(exec: E, email: &str) -> Result<bool>
where
    E: sqlx::Executor<'e, Database = sqlx::Sqlite>,
{
    let found: Option<i64> =
        sqlx::query_scalar("SELECT 1 FROM users WHERE lower(email) = ? LIMIT 1")
            .bind(email)
            .fetch_optional(exec)
            .await
            .map_err(db_err)?;
    Ok(found.is_some())
}

/// Number of organizations in the database. `hrms init` refuses to run when this is above zero.
pub async fn organization_count(store: &Store) -> Result<i64> {
    sqlx::query_scalar("SELECT COUNT(*) FROM organizations")
        .fetch_one(&store.pool)
        .await
        .map_err(db_err)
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
    // Checked before the organization row exists, so a rejected owner leaves no empty organization.
    if email_in_use(&store.pool, &owner.email.trim().to_lowercase()).await? {
        return Err(Error::Conflict("email already in use".into()));
    }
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
    let email = input.email.trim().to_lowercase();
    let password_hash = input.password.as_deref().map(hash_password).transpose()?;
    let id = new_id();
    // The checks and the insert share one BEGIN IMMEDIATE transaction, so two requests
    // cannot both link the same worker or claim the same email.
    let mut tx = store.begin().await?;
    if email_in_use(&mut *tx, &email).await? {
        return Err(Error::Conflict("email already in use".into()));
    }
    if let Some(worker_id) = input.worker_id {
        let exists: Option<i64> =
            sqlx::query_scalar("SELECT 1 FROM workers WHERE id = ? AND organization_id = ?")
                .bind(worker_id)
                .bind(actor.organization_id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(db_err)?;
        if exists.is_none() {
            return Err(Error::Validation(vec![hrms_core::FieldError::new(
                "worker_id",
                "does not exist",
            )]));
        }
        let linked: Option<i64> = sqlx::query_scalar(
            "SELECT 1 FROM users WHERE worker_id = ? AND organization_id = ? LIMIT 1",
        )
        .bind(worker_id)
        .bind(actor.organization_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_err)?;
        if linked.is_some() {
            return Err(Error::Conflict("worker already has a user".into()));
        }
    }
    sqlx::query(
        "INSERT INTO users (id, organization_id, email, display_name, password_hash, worker_id, active, created_at)
         VALUES (?, ?, ?, ?, ?, ?, 1, ?)",
    )
    .bind(id)
    .bind(actor.organization_id)
    .bind(&email)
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

/// Creates a token that never expires. See `create_token_expiring`.
pub async fn create_token(
    store: &Store,
    actor: &Actor,
    user_id: Uuid,
    name: &str,
    actor_type: ActorType,
) -> Result<String> {
    create_token_expiring(store, actor, user_id, name, actor_type, None).await
}

/// Creates a token for `user_id`, expiring at `expires_at` (`None` = never). Users may create tokens
/// for themselves; managing other users' tokens needs `UsersManage`. Returns the plaintext token once.
pub async fn create_token_expiring(
    store: &Store,
    actor: &Actor,
    user_id: Uuid,
    name: &str,
    actor_type: ActorType,
    expires_at: Option<DateTime<Utc>>,
) -> Result<String> {
    if actor.actor_type == ActorType::Agent {
        return Err(Error::Forbidden("agent tokens cannot create tokens".into()));
    }
    if actor.user_id != user_id {
        actor.require(Permission::UsersManage)?;
    }
    if actor_type == ActorType::System {
        return Err(Error::Validation(vec![hrms_core::FieldError::new(
            "actor_type",
            "must be user or agent",
        )]));
    }
    // The name is trimmed and must be 1 to 100 characters with no control characters.
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 100 || name.chars().any(char::is_control) {
        return Err(Error::Validation(vec![hrms_core::FieldError::new(
            "name",
            "must be 1 to 100 characters with no control characters",
        )]));
    }
    get_user(store, actor.organization_id, user_id).await?;
    let token = generate_token();
    let id = new_id();
    let mut tx = store.begin().await?;
    sqlx::query("INSERT INTO api_tokens (id, user_id, name, token_hash, actor_type, created_at, expires_at) VALUES (?, ?, ?, ?, ?, ?, ?)")
        .bind(id)
        .bind(user_id)
        .bind(name)
        .bind(hash_token(&token))
        .bind(actor_type.as_str())
        .bind(now())
        .bind(expires_at)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
    let view = serde_json::json!({ "user_id": user_id, "name": name, "actor_type": actor_type, "expires_at": expires_at });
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

/// A live API token joined to its user.
#[derive(sqlx::FromRow)]
struct TokenRow {
    token_id: Uuid,
    user_id: Uuid,
    organization_id: Uuid,
    actor_type: String,
    worker_id: Option<Uuid>,
    last_used_at: Option<DateTime<Utc>>,
    expires_at: Option<DateTime<Utc>>,
}

/// `last_used_at` is written at most once per this many seconds for each token.
const LAST_USED_INTERVAL_SECS: i64 = 60;

/// Resolves a bearer token to an `Actor`. Fails with `Unauthorized` when the token is unknown,
/// revoked, expired, or its user is inactive.
pub async fn authenticate(store: &Store, token: &str) -> Result<Actor> {
    let row: TokenRow = sqlx::query_as(
        "SELECT t.id AS token_id, u.id AS user_id, u.organization_id, t.actor_type, u.worker_id,
                t.last_used_at, t.expires_at
         FROM api_tokens t JOIN users u ON u.id = t.user_id
         WHERE t.token_hash = ? AND t.revoked_at IS NULL AND u.active = 1",
    )
    .bind(hash_token(token))
    .fetch_optional(&store.pool)
    .await
    .map_err(db_err)?
    .ok_or(Error::Unauthorized)?;
    let at = now();
    if row.expires_at.is_some_and(|expires| expires <= at) {
        return Err(Error::Unauthorized);
    }
    let stale = match row.last_used_at {
        None => true,
        Some(last) => (at - last).num_seconds() >= LAST_USED_INTERVAL_SECS,
    };
    if stale {
        sqlx::query("UPDATE api_tokens SET last_used_at = ? WHERE id = ?")
            .bind(at)
            .bind(row.token_id)
            .execute(&store.pool)
            .await
            .map_err(db_err)?;
    }
    let (user_id, organization_id, worker_id) = (row.user_id, row.organization_id, row.worker_id);
    let actor_type = row.actor_type;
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

/// Failed sign-ins for `email` in the window, counting at most `LOGIN_EMAIL_LIMIT` (newest first).
async fn recent_email_failures(store: &Store, email: &str, cutoff: DateTime<Utc>) -> Result<usize> {
    let rows: Vec<(DateTime<Utc>,)> =
        sqlx::query_as("SELECT at FROM login_failures WHERE email = ? ORDER BY id DESC LIMIT ?")
            .bind(email)
            .bind(accounts::LOGIN_EMAIL_LIMIT as i64)
            .fetch_all(&store.pool)
            .await
            .map_err(db_err)?;
    Ok(rows.iter().filter(|(at,)| *at >= cutoff).count())
}

/// Failed sign-ins from `ip` in the window, counting at most `LOGIN_IP_LIMIT` (newest first).
async fn recent_ip_failures(store: &Store, ip: &str, cutoff: DateTime<Utc>) -> Result<usize> {
    let rows: Vec<(DateTime<Utc>,)> =
        sqlx::query_as("SELECT at FROM login_failures WHERE ip = ? ORDER BY id DESC LIMIT ?")
            .bind(ip)
            .bind(accounts::LOGIN_IP_LIMIT as i64)
            .fetch_all(&store.pool)
            .await
            .map_err(db_err)?;
    Ok(rows.iter().filter(|(at,)| *at >= cutoff).count())
}

/// Email + password sign-in. Returns a new `user` token that expires after `SESSION_DAYS`.
/// Emails are compared lowercase. Legacy databases may hold one email for several users,
/// so every active match is tried and the first whose password verifies wins.
///
/// Rate limit (PLT-7): when the email has `LOGIN_EMAIL_LIMIT` failures, or `ip` has `LOGIN_IP_LIMIT`,
/// in the last `LOGIN_WINDOW_MINUTES`, this returns `TooManyRequests` without checking the password.
/// Each failure is recorded; a success clears the email's failures.
pub async fn login(store: &Store, email: &str, password: &str, ip: &str) -> Result<String> {
    let email = email.trim().to_lowercase();
    let cutoff = now() - Duration::minutes(accounts::LOGIN_WINDOW_MINUTES);
    let by_email = recent_email_failures(store, &email, cutoff).await?;
    let by_ip = recent_ip_failures(store, ip, cutoff).await?;
    if accounts::login_blocked(by_email, by_ip) {
        return Err(Error::TooManyRequests(format!(
            "too many failed sign-in attempts; try again in {} minutes",
            accounts::LOGIN_WINDOW_MINUTES
        )));
    }
    let rows: Vec<(Uuid, Uuid, Option<String>)> = sqlx::query_as(
        "SELECT id, organization_id, password_hash FROM users
         WHERE lower(email) = ? AND active = 1 ORDER BY created_at",
    )
    .bind(&email)
    .fetch_all(&store.pool)
    .await
    .map_err(db_err)?;
    for (user_id, org_id, hash) in rows {
        let Some(hash) = hash else { continue };
        let Ok(parsed) = PasswordHash::new(&hash) else {
            continue;
        };
        if Argon2::default()
            .verify_password(password.as_bytes(), &parsed)
            .is_err()
        {
            continue;
        }
        let roles = load_roles(store, user_id).await?;
        let actor = Actor {
            user_id,
            organization_id: org_id,
            actor_type: ActorType::User,
            roles,
            worker_id: None,
        };
        sqlx::query("DELETE FROM login_failures WHERE email = ?")
            .bind(&email)
            .execute(&store.pool)
            .await
            .map_err(db_err)?;
        return create_token_expiring(
            store,
            &actor,
            user_id,
            "session",
            ActorType::User,
            Some(accounts::session_expires_at(now())),
        )
        .await;
    }
    sqlx::query("INSERT INTO login_failures (email, ip, at) VALUES (?, ?, ?)")
        .bind(&email)
        .bind(ip)
        .bind(now())
        .execute(&store.pool)
        .await
        .map_err(db_err)?;
    Err(Error::Unauthorized)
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
            login(&store, "owner@example.com", "wrong password!", "test-ip")
                .await
                .is_err()
        );
        let t = login(
            &store,
            "owner@example.com",
            "correct horse battery",
            "test-ip",
        )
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

    fn sample_user(email: &str, worker_id: Option<Uuid>) -> NewUser {
        NewUser {
            email: email.into(),
            display_name: "Someone".into(),
            password: None,
            roles: vec![AccessRole::Employee],
            worker_id,
        }
    }

    fn sample_worker(employer_id: Uuid) -> hrms_core::workers::NewWorker {
        use hrms_core::workers::{FlsaStatus, NewWorker, WorkerStatus, WorkerType};
        NewWorker {
            legal_first_name: "Ada".into(),
            legal_middle_name: None,
            legal_last_name: "Lovelace".into(),
            preferred_name: None,
            email: None,
            phone: None,
            address: None,
            custom_fields: Default::default(),
            worker_type: WorkerType::Employee,
            status: WorkerStatus::Candidate,
            legal_employer_id: employer_id,
            home_location_id: None,
            department_id: None,
            manager_id: None,
            flsa_status: Some(FlsaStatus::NonExempt),
            contractor_entity: None,
            business_name: None,
            start_date: None,
            end_date: None,
        }
    }

    async fn new_worker(store: &Store, owner: &Actor) -> Uuid {
        use hrms_core::organization::{Address, NewLegalEmployer};
        let employer = crate::organization::create_legal_employer(
            store,
            owner,
            NewLegalEmployer {
                name: "Studio LLC".into(),
                ein: None,
                address: Address {
                    line1: "1 Main St".into(),
                    line2: None,
                    city: "Orlando".into(),
                    state: "FL".into(),
                    postal_code: "32801".into(),
                },
            },
        )
        .await
        .unwrap();
        crate::workers::create_worker(store, owner, sample_worker(employer.id))
            .await
            .unwrap()
            .id
    }

    fn fields(r: Result<impl std::fmt::Debug>) -> Vec<String> {
        let Err(Error::Validation(errs)) = r else {
            panic!("expected validation error, got {r:?}")
        };
        errs.into_iter().map(|e| e.field).collect()
    }

    #[tokio::test]
    async fn agent_token_cannot_create_tokens_users_or_read_sensitive() {
        let (store, owner) = crate::testing::setup().await;
        let worker_id = new_worker(&store, &owner).await;
        // A user linked to the worker, with an agent token.
        let linked = create_user(
            &store,
            &owner,
            NewUser {
                worker_id: Some(worker_id),
                ..sample_user("linked@test.dev", None)
            },
        )
        .await
        .unwrap();
        let linked_agent_token =
            create_token(&store, &owner, linked.id, "claude", ActorType::Agent)
                .await
                .unwrap();
        let linked_agent = authenticate(&store, &linked_agent_token).await.unwrap();
        assert!(linked_agent.is_self(worker_id));

        let owner_agent_token =
            create_token(&store, &owner, owner.user_id, "claude", ActorType::Agent)
                .await
                .unwrap();
        let owner_agent = authenticate(&store, &owner_agent_token).await.unwrap();
        assert!(owner_agent.roles.contains(&AccessRole::Owner));

        for agent in [&owner_agent, &linked_agent] {
            assert!(matches!(
                create_token(&store, agent, agent.user_id, "x", ActorType::User).await,
                Err(Error::Forbidden(_))
            ));
            assert!(matches!(
                create_user(&store, agent, sample_user("new@test.dev", None)).await,
                Err(Error::Forbidden(_))
            ));
            assert!(matches!(
                crate::workers::get_sensitive(&store, agent, worker_id).await,
                Err(Error::Forbidden(_))
            ));
            assert!(matches!(
                crate::workers::set_sensitive(
                    &store,
                    agent,
                    worker_id,
                    hrms_core::workers::SensitivePatch::default()
                )
                .await,
                Err(Error::Forbidden(_))
            ));
        }
        // The same linked person, signed in as a user, reads their own data.
        let human = create_token(&store, &owner, linked.id, "web", ActorType::User)
            .await
            .unwrap();
        let human = authenticate(&store, &human).await.unwrap();
        assert!(
            crate::workers::get_sensitive(&store, &human, worker_id)
                .await
                .is_ok()
        );
    }

    #[tokio::test]
    async fn create_user_checks_worker_link() {
        let (store, owner) = crate::testing::setup().await;
        let missing = create_user(
            &store,
            &owner,
            sample_user("a@test.dev", Some(Uuid::now_v7())),
        )
        .await;
        assert_eq!(fields(missing), ["worker_id"]);

        let worker_id = new_worker(&store, &owner).await;
        create_user(&store, &owner, sample_user("b@test.dev", Some(worker_id)))
            .await
            .unwrap();
        let second = create_user(&store, &owner, sample_user("c@test.dev", Some(worker_id))).await;
        assert!(matches!(second, Err(Error::Conflict(m)) if m == "worker already has a user"));
    }

    #[tokio::test]
    async fn create_user_rejects_worker_from_another_organization() {
        let (store, owner) = crate::testing::setup().await;
        let other_worker = {
            let other = init_organization(&store, "Other", sample_user("o@other.dev", None))
                .await
                .unwrap();
            let other = authenticate(&store, &other.token).await.unwrap();
            new_worker(&store, &other).await
        };
        let r = create_user(
            &store,
            &owner,
            sample_user("x@test.dev", Some(other_worker)),
        )
        .await;
        assert_eq!(fields(r), ["worker_id"]);
    }

    #[tokio::test]
    async fn emails_are_unique_across_organizations_and_case_insensitive() {
        let (store, owner) = crate::testing::setup().await;
        create_user(&store, &owner, sample_user("Dup@Example.com", None))
            .await
            .unwrap();
        let same_case = create_user(&store, &owner, sample_user("dup@example.com", None)).await;
        assert!(matches!(same_case, Err(Error::Conflict(m)) if m == "email already in use"));

        // A second organization may not reuse an email from the first.
        let second =
            init_organization(&store, "Second", sample_user("DUP@example.com", None)).await;
        assert!(matches!(second, Err(Error::Conflict(m)) if m == "email already in use"));
        // And the rejected organization was not left behind.
        assert_eq!(organization_count(&store).await.unwrap(), 1);
    }

    #[tokio::test]
    async fn login_ignores_email_case() {
        let store = Store::memory().await.unwrap();
        init_organization(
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
        let t = login(
            &store,
            "  OWNER@example.COM ",
            "correct horse battery",
            "test-ip",
        )
        .await
        .unwrap();
        assert!(authenticate(&store, &t).await.is_ok());
    }

    #[tokio::test]
    async fn login_tries_every_account_with_the_email() {
        let store = Store::memory().await.unwrap();
        // Legacy data: the same email in two organizations, with different passwords.
        init_organization(
            &store,
            "First",
            NewUser {
                email: "shared@example.com".into(),
                display_name: "First".into(),
                password: Some("first password 1".into()),
                roles: vec![],
                worker_id: None,
            },
        )
        .await
        .unwrap();
        let org2 = new_id();
        sqlx::query("INSERT INTO organizations (id, name, created_at) VALUES (?, ?, ?)")
            .bind(org2)
            .bind("Second")
            .bind(now())
            .execute(&store.pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO users (id, organization_id, email, display_name, password_hash, worker_id, active, created_at)
             VALUES (?, ?, ?, ?, ?, NULL, 1, ?)",
        )
        .bind(new_id())
        .bind(org2)
        .bind("shared@example.com")
        .bind("Second")
        .bind(hash_password("second password 2").unwrap())
        .bind(now())
        .execute(&store.pool)
        .await
        .unwrap();

        let t = login(&store, "shared@example.com", "second password 2", "test-ip")
            .await
            .unwrap();
        assert_eq!(
            authenticate(&store, &t).await.unwrap().organization_id,
            org2
        );
        assert!(matches!(
            login(&store, "shared@example.com", "wrong password!", "test-ip").await,
            Err(Error::Unauthorized)
        ));
    }
}
