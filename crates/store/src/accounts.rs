//! WP-203: accounts. Invites, password reset, and ending a session (logout).
//!
//! Link tokens (`link_tokens`) are one-time: the plain token goes only into an email, the database
//! keeps its SHA-256, and consuming a link sets `used_at`. Sessions are `user` API tokens made by
//! `users::create_token_expiring`. Login rate limiting lives in `users::login`.
use argon2::Argon2;
use argon2::password_hash::PasswordHasher;
use chrono::{DateTime, Utc};
use hrms_core::accounts::{self, Invite, InviteView, LinkPurpose};
use hrms_core::auth::{AccessRole, Actor, ActorType, Permission};
use hrms_core::ids::new_id;
use hrms_core::notifications::NewNotification;
use hrms_core::{Error, FieldError, Result};
use rand::RngCore;
use serde_json::json;
use sqlx::Sqlite;
use uuid::Uuid;

use crate::Store;
use crate::audit;
use crate::db::{Tx, db_err, now};
use crate::notifications::notify;
use crate::users;

/// A link token joined to its user and organization.
#[derive(sqlx::FromRow)]
struct LinkRow {
    id: Uuid,
    user_id: Uuid,
    organization_id: Uuid,
    expires_at: DateTime<Utc>,
    used_at: Option<DateTime<Utc>>,
    email: String,
    display_name: String,
    active: bool,
    organization_name: String,
}

/// The worker fields an invite needs.
#[derive(sqlx::FromRow)]
struct WorkerRow {
    legal_first_name: String,
    preferred_name: Option<String>,
    legal_last_name: String,
    email: Option<String>,
    worker_type: String,
}

/// Finds a link of `purpose` by its plain token, whatever its state.
async fn find_link<'e, E>(exec: E, token: &str, purpose: LinkPurpose) -> Result<Option<LinkRow>>
where
    E: sqlx::Executor<'e, Database = Sqlite>,
{
    sqlx::query_as::<_, LinkRow>(
        "SELECT l.id, l.user_id, l.organization_id, l.expires_at, l.used_at,
                u.email, u.display_name, u.active, o.name AS organization_name
         FROM link_tokens l
         JOIN users u ON u.id = l.user_id
         JOIN organizations o ON o.id = l.organization_id
         WHERE l.token_hash = ? AND l.purpose = ?",
    )
    .bind(accounts::hash_link_token(token))
    .bind(purpose.as_str())
    .fetch_optional(exec)
    .await
    .map_err(db_err)
}

/// The link, if it can still be used (not consumed, not expired, user active). `missing` names the
/// link in the `NotFound` error.
async fn usable_link<'e, E>(
    exec: E,
    token: &str,
    purpose: LinkPurpose,
    missing: &'static str,
) -> Result<LinkRow>
where
    E: sqlx::Executor<'e, Database = Sqlite>,
{
    let row = find_link(exec, token, purpose)
        .await?
        .ok_or(Error::NotFound(missing))?;
    if !row.active || !accounts::link_is_usable(row.expires_at, row.used_at, now()) {
        return Err(Error::NotFound(missing));
    }
    Ok(row)
}

/// Marks a link consumed. Returns false when it was already consumed.
async fn consume_link(tx: &mut Tx, link_id: Uuid) -> Result<bool> {
    let done = sqlx::query("UPDATE link_tokens SET used_at = ? WHERE id = ? AND used_at IS NULL")
        .bind(now())
        .bind(link_id)
        .execute(&mut **tx)
        .await
        .map_err(db_err)?;
    Ok(done.rows_affected() == 1)
}

/// Issues a new link for the user and purpose. Older unused links of that purpose are marked used.
/// Returns the plain token and when it expires.
async fn issue_link(
    tx: &mut Tx,
    organization_id: Uuid,
    user_id: Uuid,
    purpose: LinkPurpose,
) -> Result<(String, DateTime<Utc>)> {
    let issued = now();
    sqlx::query(
        "UPDATE link_tokens SET used_at = ? WHERE user_id = ? AND purpose = ? AND used_at IS NULL",
    )
    .bind(issued)
    .bind(user_id)
    .bind(purpose.as_str())
    .execute(&mut **tx)
    .await
    .map_err(db_err)?;
    let (plain, hash) = accounts::new_link_token();
    let expires_at = purpose.expires_at(issued);
    sqlx::query(
        "INSERT INTO link_tokens (id, organization_id, user_id, purpose, token_hash, expires_at, used_at, created_at)
         VALUES (?, ?, ?, ?, ?, ?, NULL, ?)",
    )
    .bind(new_id())
    .bind(organization_id)
    .bind(user_id)
    .bind(purpose.as_str())
    .bind(hash)
    .bind(expires_at)
    .bind(issued)
    .execute(&mut **tx)
    .await
    .map_err(db_err)?;
    Ok((plain, expires_at))
}

/// Queues the email that carries a link. The link path is `/invite/{token}` or `/reset/{token}`;
/// `notify` adds the public base URL. The email holds nothing but the link.
async fn queue_link_email(
    tx: &mut Tx,
    organization_id: Uuid,
    to: &str,
    purpose: LinkPurpose,
    token: &str,
    organization_name: &str,
) -> Result<()> {
    let (kind, title, body, path) = match purpose {
        LinkPurpose::Invite => (
            "invite",
            format!("Join {organization_name}"),
            format!(
                "You have been invited to {organization_name}. Set your password with the link below. \
                 The link works once and expires in 7 days."
            ),
            format!("/invite/{token}"),
        ),
        LinkPurpose::PasswordReset => (
            "password_reset",
            "Reset your password".to_string(),
            "Use the link below to choose a new password. The link works once and expires in 1 hour. \
             If you did not ask for this, you can ignore this email."
                .to_string(),
            format!("/reset/{token}"),
        ),
    };
    notify(
        tx,
        NewNotification {
            organization_id,
            user_id: None,
            email_to: Some(to.to_string()),
            kind: kind.to_string(),
            title,
            body,
            link: Some(path),
        },
    )
    .await
}

async fn organization_name(tx: &mut Tx, organization_id: Uuid) -> Result<String> {
    sqlx::query_scalar("SELECT name FROM organizations WHERE id = ?")
        .bind(organization_id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(db_err)?
        .ok_or(Error::NotFound("organization"))
}

async fn email_in_use(tx: &mut Tx, email: &str) -> Result<bool> {
    let found: Option<i64> =
        sqlx::query_scalar("SELECT 1 FROM users WHERE lower(email) = ? LIMIT 1")
            .bind(email)
            .fetch_optional(&mut **tx)
            .await
            .map_err(db_err)?;
    Ok(found.is_some())
}

/// Password hash in the same scheme as `users` (argon2id, default parameters).
fn hash_password(password: &str) -> Result<String> {
    let mut salt = [0u8; 16];
    rand::rng().fill_bytes(&mut salt);
    Ok(Argon2::default()
        .hash_password_with_salt(password.as_bytes(), &salt)
        .map_err(Error::internal)?
        .to_string())
}

async fn set_password(tx: &mut Tx, user_id: Uuid, password: &str) -> Result<()> {
    let hash = hash_password(password)?;
    sqlx::query("UPDATE users SET password_hash = ? WHERE id = ?")
        .bind(hash)
        .bind(user_id)
        .execute(&mut **tx)
        .await
        .map_err(db_err)?;
    Ok(())
}

/// Opens a 30-day session for a user who has just proved who they are (accepted an invite or
/// reset a password). Runs after the caller's transaction commits: token creation opens its own.
async fn start_session(store: &Store, organization_id: Uuid, user_id: Uuid) -> Result<String> {
    // `create_token_expiring` reads only the ids and the actor type from this actor.
    let actor = Actor {
        user_id,
        organization_id,
        actor_type: ActorType::User,
        roles: Vec::new(),
        worker_id: None,
    };
    users::create_token_expiring(
        store,
        &actor,
        user_id,
        "session",
        ActorType::User,
        Some(accounts::session_expires_at(now())),
    )
    .await
}

/// The user acting on their own account (accept, reset). Used as the audit actor.
fn self_actor(link: &LinkRow) -> Actor {
    Actor {
        user_id: link.user_id,
        organization_id: link.organization_id,
        actor_type: ActorType::User,
        roles: Vec::new(),
        worker_id: None,
    }
}

/// Creates (or reuses) the user for a worker and issues an invite link, inside the caller's
/// transaction. The worker's linked user is reused; otherwise a user with no password is created
/// with the role for the worker type (Employee or Contractor) and the worker's email.
///
/// For other modules (offers). The caller checks its own permission before calling.
pub async fn create_invite_in_tx(tx: &mut Tx, actor: &Actor, worker_id: Uuid) -> Result<Invite> {
    let worker: WorkerRow = sqlx::query_as(
        "SELECT legal_first_name, preferred_name, legal_last_name, email, worker_type
         FROM workers WHERE id = ? AND organization_id = ?",
    )
    .bind(worker_id)
    .bind(actor.organization_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db_err)?
    .ok_or(Error::NotFound("worker"))?;

    let linked: Option<(Uuid,)> =
        sqlx::query_as("SELECT id FROM users WHERE organization_id = ? AND worker_id = ? LIMIT 1")
            .bind(actor.organization_id)
            .bind(worker_id)
            .fetch_optional(&mut **tx)
            .await
            .map_err(db_err)?;
    let user_id = match linked {
        Some((id,)) => id,
        None => {
            let email = worker
                .email
                .as_deref()
                .map(|e| e.trim().to_lowercase())
                .filter(|e| !e.is_empty())
                .ok_or_else(|| {
                    Error::Validation(vec![FieldError::new(
                        "email",
                        "the worker has no email address to invite",
                    )])
                })?;
            if email_in_use(tx, &email).await? {
                return Err(Error::Conflict("email already in use".into()));
            }
            let role = if worker.worker_type == "contractor" {
                AccessRole::Contractor
            } else {
                AccessRole::Employee
            };
            let display_name = match worker.preferred_name.as_deref() {
                Some(p) if !p.trim().is_empty() => p.trim().to_string(),
                _ => format!("{} {}", worker.legal_first_name, worker.legal_last_name),
            };
            let id = new_id();
            sqlx::query(
                "INSERT INTO users (id, organization_id, email, display_name, password_hash, worker_id, active, created_at)
                 VALUES (?, ?, ?, ?, NULL, ?, 1, ?)",
            )
            .bind(id)
            .bind(actor.organization_id)
            .bind(&email)
            .bind(&display_name)
            .bind(worker_id)
            .bind(now())
            .execute(&mut **tx)
            .await
            .map_err(db_err)?;
            sqlx::query("INSERT INTO user_roles (user_id, role) VALUES (?, ?)")
                .bind(id)
                .bind(role.as_str())
                .execute(&mut **tx)
                .await
                .map_err(db_err)?;
            let view = json!({ "email": email, "worker_id": worker_id, "roles": [role] });
            audit::record(tx, actor, "create", "user", id, None::<&()>, Some(&view)).await?;
            id
        }
    };
    invite_user_in_tx(tx, actor, user_id).await
}

/// Issues an invite link for an existing user and queues the email. Inside the caller's transaction.
async fn invite_user_in_tx(tx: &mut Tx, actor: &Actor, user_id: Uuid) -> Result<Invite> {
    let (email, active): (String, bool) =
        sqlx::query_as("SELECT email, active FROM users WHERE id = ? AND organization_id = ?")
            .bind(user_id)
            .bind(actor.organization_id)
            .fetch_optional(&mut **tx)
            .await
            .map_err(db_err)?
            .ok_or(Error::NotFound("user"))?;
    if !active {
        return Err(Error::Conflict("user is deactivated".into()));
    }
    let org_name = organization_name(tx, actor.organization_id).await?;
    let (token, expires_at) =
        issue_link(tx, actor.organization_id, user_id, LinkPurpose::Invite).await?;
    queue_link_email(
        tx,
        actor.organization_id,
        &email,
        LinkPurpose::Invite,
        &token,
        &org_name,
    )
    .await?;
    audit::record(
        tx,
        actor,
        "invite",
        "user",
        user_id,
        None::<&()>,
        Some(&json!({ "purpose": "invite" })),
    )
    .await?;
    Ok(Invite {
        user_id,
        email,
        expires_at,
    })
}

/// Creates (or reuses) the user for a worker and emails an invite. Needs `UsersManage` (human only).
pub async fn invite_worker(store: &Store, actor: &Actor, worker_id: Uuid) -> Result<Invite> {
    actor.require(Permission::UsersManage)?;
    let mut tx = store.begin().await?;
    let invite = create_invite_in_tx(&mut tx, actor, worker_id).await?;
    tx.commit().await.map_err(db_err)?;
    Ok(invite)
}

/// Emails an invite to an existing user. Needs `UsersManage` (human only).
pub async fn invite_user(store: &Store, actor: &Actor, user_id: Uuid) -> Result<Invite> {
    actor.require(Permission::UsersManage)?;
    let mut tx = store.begin().await?;
    let invite = invite_user_in_tx(&mut tx, actor, user_id).await?;
    tx.commit().await.map_err(db_err)?;
    Ok(invite)
}

/// What an invitee sees before setting a password. `NotFound` when the token is unknown, used, or expired.
pub async fn get_invite(store: &Store, token: &str) -> Result<InviteView> {
    let link = usable_link(&store.pool, token, LinkPurpose::Invite, "invite").await?;
    Ok(InviteView {
        email: link.email,
        display_name: link.display_name,
        organization_name: link.organization_name,
        expires_at: link.expires_at,
    })
}

/// Sets the password, consumes the invite and returns a 30-day session token.
/// `NotFound` when the invite is unusable; `Validation` on a bad password (checked first).
pub async fn accept_invite(store: &Store, token: &str, password: &str) -> Result<String> {
    accounts::validate_password(password)?;
    let mut tx = store.begin().await?;
    let link = usable_link(&mut *tx, token, LinkPurpose::Invite, "invite").await?;
    if !consume_link(&mut tx, link.id).await? {
        return Err(Error::NotFound("invite"));
    }
    set_password(&mut tx, link.user_id, password).await?;
    audit::record(
        &mut tx,
        &self_actor(&link),
        "accept_invite",
        "user",
        link.user_id,
        None::<&()>,
        Some(&json!({ "purpose": "invite" })),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    start_session(store, link.organization_id, link.user_id).await
}

/// Emails a password-reset link to each active user with this email. Always `Ok`, whether or not
/// anyone matched, so the response never reveals which emails have accounts.
pub async fn request_password_reset(store: &Store, email: &str) -> Result<()> {
    let email = email.trim().to_lowercase();
    let mut tx = store.begin().await?;
    let matches: Vec<(Uuid, Uuid, String)> = sqlx::query_as(
        "SELECT id, organization_id, email FROM users WHERE lower(email) = ? AND active = 1",
    )
    .bind(&email)
    .fetch_all(&mut *tx)
    .await
    .map_err(db_err)?;
    for (user_id, organization_id, to) in matches {
        let org_name = organization_name(&mut tx, organization_id).await?;
        let (token, _) = issue_link(
            &mut tx,
            organization_id,
            user_id,
            LinkPurpose::PasswordReset,
        )
        .await?;
        queue_link_email(
            &mut tx,
            organization_id,
            &to,
            LinkPurpose::PasswordReset,
            &token,
            &org_name,
        )
        .await?;
    }
    tx.commit().await.map_err(db_err)?;
    Ok(())
}

/// Sets a new password from a reset link, consumes the link, revokes the user's other sign-in
/// sessions (`actor_type = user` tokens; agent tokens stay), and returns a new 30-day session token.
pub async fn reset_password(store: &Store, token: &str, password: &str) -> Result<String> {
    accounts::validate_password(password)?;
    let mut tx = store.begin().await?;
    let link = usable_link(
        &mut *tx,
        token,
        LinkPurpose::PasswordReset,
        "password reset",
    )
    .await?;
    if !consume_link(&mut tx, link.id).await? {
        return Err(Error::NotFound("password reset"));
    }
    set_password(&mut tx, link.user_id, password).await?;
    sqlx::query(
        "UPDATE api_tokens SET revoked_at = ?
         WHERE user_id = ? AND actor_type = 'user' AND revoked_at IS NULL",
    )
    .bind(now())
    .bind(link.user_id)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    audit::record(
        &mut tx,
        &self_actor(&link),
        "reset_password",
        "user",
        link.user_id,
        None::<&()>,
        None::<&()>,
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    start_session(store, link.organization_id, link.user_id).await
}

/// Revokes the token the caller signed in with. `Unauthorized` if it is no longer live.
pub async fn logout(store: &Store, actor: &Actor, token: &str) -> Result<()> {
    let mut tx = store.begin().await?;
    let (token_id,): (Uuid,) = sqlx::query_as(
        "SELECT id FROM api_tokens WHERE token_hash = ? AND user_id = ? AND revoked_at IS NULL",
    )
    .bind(hrms_core::accounts::sha256_hex(token))
    .bind(actor.user_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_err)?
    .ok_or(Error::Unauthorized)?;
    sqlx::query("UPDATE api_tokens SET revoked_at = ? WHERE id = ?")
        .bind(now())
        .bind(token_id)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
    audit::record(
        &mut tx,
        actor,
        "logout",
        "api_token",
        token_id,
        None::<&()>,
        None::<&()>,
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::users::{authenticate, create_user, login};
    use hrms_core::auth::ActorType;

    /// The plain link token from the newest email to `to` whose link starts with `marker`.
    async fn token_from_email(store: &Store, to: &str, marker: &str) -> String {
        let bodies: Vec<(String,)> = sqlx::query_as(
            "SELECT body FROM email_outbox WHERE to_address = ? ORDER BY created_at DESC, id DESC",
        )
        .bind(to)
        .fetch_all(&store.pool)
        .await
        .unwrap();
        let body = &bodies.first().expect("an email was queued").0;
        let start = body.find(marker).expect("link in email") + marker.len();
        body[start..start + 64].to_string()
    }

    async fn email_count(store: &Store, to: &str) -> i64 {
        sqlx::query_scalar("SELECT COUNT(*) FROM email_outbox WHERE to_address = ?")
            .bind(to)
            .fetch_one(&store.pool)
            .await
            .unwrap()
    }

    fn sample_worker(employer_id: Uuid, email: &str) -> hrms_core::workers::NewWorker {
        use hrms_core::workers::{FlsaStatus, NewWorker, WorkerStatus, WorkerType};
        NewWorker {
            legal_first_name: "Ada".into(),
            legal_middle_name: None,
            legal_last_name: "Lovelace".into(),
            preferred_name: None,
            email: Some(email.into()),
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

    /// A worker with the given email, in a fresh organization whose owner is returned.
    async fn worker_with_email(store: &Store, owner: &Actor, email: &str) -> Uuid {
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
        crate::workers::create_worker(store, owner, sample_worker(employer.id, email))
            .await
            .unwrap()
            .id
    }

    const PASSWORD: &str = "correct horse battery";

    #[tokio::test]
    async fn invite_accept_then_login() {
        let (store, owner) = crate::testing::setup().await;
        let worker = worker_with_email(&store, &owner, "ada@test.dev").await;
        let invite = invite_worker(&store, &owner, worker).await.unwrap();
        assert_eq!(invite.email, "ada@test.dev");

        let token = token_from_email(&store, "ada@test.dev", "/invite/").await;
        let view = get_invite(&store, &token).await.unwrap();
        assert_eq!(view.email, "ada@test.dev");
        assert_eq!(view.organization_name, "Test Org");

        let session = accept_invite(&store, &token, PASSWORD).await.unwrap();
        let actor = authenticate(&store, &session).await.unwrap();
        assert_eq!(actor.user_id, invite.user_id);
        assert_eq!(actor.actor_type, ActorType::User);
        assert!(login(&store, "ada@test.dev", PASSWORD, "ip").await.is_ok());
    }

    #[tokio::test]
    async fn invite_reuses_the_linked_user_and_gives_contractors_their_role() {
        let (store, owner) = crate::testing::setup().await;
        let worker = worker_with_email(&store, &owner, "ada@test.dev").await;
        let first = invite_worker(&store, &owner, worker).await.unwrap();
        let again = invite_worker(&store, &owner, worker).await.unwrap();
        assert_eq!(first.user_id, again.user_id);
        // The first link is retired when a new one is issued.
        let active: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM link_tokens WHERE user_id = ? AND purpose = 'invite' AND used_at IS NULL",
        )
        .bind(first.user_id)
        .fetch_one(&store.pool)
        .await
        .unwrap();
        assert_eq!(active, 1);
        let roles: Vec<(String,)> = sqlx::query_as("SELECT role FROM user_roles WHERE user_id = ?")
            .bind(first.user_id)
            .fetch_all(&store.pool)
            .await
            .unwrap();
        assert_eq!(roles, [("employee".to_string(),)]);
    }

    #[tokio::test]
    async fn contractor_invite_gets_contractor_role() {
        let (store, owner) = crate::testing::setup().await;
        use hrms_core::organization::{Address, NewLegalEmployer};
        let employer = crate::organization::create_legal_employer(
            &store,
            &owner,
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
        let mut new = sample_worker(employer.id, "kim@test.dev");
        new.worker_type = hrms_core::workers::WorkerType::Contractor;
        new.flsa_status = None;
        new.contractor_entity = Some(hrms_core::workers::ContractorEntity::Individual);
        let worker = crate::workers::create_worker(&store, &owner, new)
            .await
            .unwrap()
            .id;
        let invite = invite_worker(&store, &owner, worker).await.unwrap();
        let role: String = sqlx::query_scalar("SELECT role FROM user_roles WHERE user_id = ?")
            .bind(invite.user_id)
            .fetch_one(&store.pool)
            .await
            .unwrap();
        assert_eq!(role, "contractor");
    }

    #[tokio::test]
    async fn reused_or_expired_invite_is_not_found() {
        let (store, owner) = crate::testing::setup().await;
        let worker = worker_with_email(&store, &owner, "ada@test.dev").await;
        invite_worker(&store, &owner, worker).await.unwrap();
        let token = token_from_email(&store, "ada@test.dev", "/invite/").await;
        accept_invite(&store, &token, PASSWORD).await.unwrap();
        assert!(matches!(
            get_invite(&store, &token).await,
            Err(Error::NotFound("invite"))
        ));
        assert!(matches!(
            accept_invite(&store, &token, PASSWORD).await,
            Err(Error::NotFound("invite"))
        ));

        // A second invite, expired by time.
        invite_worker(&store, &owner, worker).await.unwrap();
        let token = token_from_email(&store, "ada@test.dev", "/invite/").await;
        sqlx::query("UPDATE link_tokens SET expires_at = ? WHERE token_hash = ?")
            .bind(now() - chrono::Duration::hours(1))
            .bind(accounts::hash_link_token(&token))
            .execute(&store.pool)
            .await
            .unwrap();
        assert!(matches!(
            get_invite(&store, &token).await,
            Err(Error::NotFound("invite"))
        ));
        assert!(matches!(
            accept_invite(&store, &token, PASSWORD).await,
            Err(Error::NotFound("invite"))
        ));
    }

    #[tokio::test]
    async fn invite_needs_users_manage_and_is_refused_to_agents() {
        let (store, owner) = crate::testing::setup().await;
        let worker = worker_with_email(&store, &owner, "ada@test.dev").await;
        let hr = crate::testing::actor_with(&store, &owner, &[AccessRole::HrAdmin]).await;
        assert!(matches!(
            invite_worker(&store, &hr, worker).await,
            Err(Error::Forbidden(_))
        ));
        let agent_token =
            users::create_token(&store, &owner, owner.user_id, "claude", ActorType::Agent)
                .await
                .unwrap();
        let agent = authenticate(&store, &agent_token).await.unwrap();
        assert!(matches!(
            invite_worker(&store, &agent, worker).await,
            Err(Error::Forbidden(_))
        ));
        assert_eq!(email_count(&store, "ada@test.dev").await, 0);
    }

    #[tokio::test]
    async fn invite_user_is_scoped_to_the_organization() {
        let (store, owner) = crate::testing::setup().await;
        let other = crate::testing::bootstrap(&store).await;
        let other = authenticate(&store, &other.token).await.unwrap();
        let outsider = create_user(
            &store,
            &other,
            users::NewUser {
                email: "out@test.dev".into(),
                display_name: "Out".into(),
                password: None,
                roles: vec![AccessRole::Employee],
                worker_id: None,
            },
        )
        .await
        .unwrap();
        assert!(matches!(
            invite_user(&store, &owner, outsider.id).await,
            Err(Error::NotFound("user"))
        ));
    }

    #[tokio::test]
    async fn short_password_is_rejected_before_the_link_is_used() {
        let (store, owner) = crate::testing::setup().await;
        let worker = worker_with_email(&store, &owner, "ada@test.dev").await;
        invite_worker(&store, &owner, worker).await.unwrap();
        let token = token_from_email(&store, "ada@test.dev", "/invite/").await;
        assert!(matches!(
            accept_invite(&store, &token, "short").await,
            Err(Error::Validation(_))
        ));
        assert!(get_invite(&store, &token).await.is_ok(), "still usable");
    }

    #[tokio::test]
    async fn forgot_for_unknown_email_sends_nothing() {
        let (store, _owner) = crate::testing::setup().await;
        request_password_reset(&store, "nobody@test.dev")
            .await
            .unwrap();
        let rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM email_outbox")
            .fetch_one(&store.pool)
            .await
            .unwrap();
        assert_eq!(rows, 0);
    }

    #[tokio::test]
    async fn reset_revokes_other_sessions_and_keeps_agent_tokens() {
        let (store, owner) = crate::testing::setup().await;
        let worker = worker_with_email(&store, &owner, "ada@test.dev").await;
        let invite = invite_worker(&store, &owner, worker).await.unwrap();
        let token = token_from_email(&store, "ada@test.dev", "/invite/").await;
        let old_session = accept_invite(&store, &token, PASSWORD).await.unwrap();
        let user_actor = Actor {
            user_id: invite.user_id,
            organization_id: owner.organization_id,
            actor_type: ActorType::User,
            roles: vec![AccessRole::Employee],
            worker_id: None,
        };
        let agent = users::create_token(
            &store,
            &user_actor,
            invite.user_id,
            "agent",
            ActorType::Agent,
        )
        .await
        .unwrap();

        request_password_reset(&store, "ADA@test.dev")
            .await
            .unwrap();
        let reset = token_from_email(&store, "ada@test.dev", "/reset/").await;
        let new_session = reset_password(&store, &reset, "a brand new password")
            .await
            .unwrap();

        assert!(matches!(
            authenticate(&store, &old_session).await,
            Err(Error::Unauthorized)
        ));
        assert!(authenticate(&store, &new_session).await.is_ok());
        assert!(authenticate(&store, &agent).await.is_ok());
        assert!(
            login(&store, "ada@test.dev", "a brand new password", "ip")
                .await
                .is_ok()
        );
        // The reset link is single use.
        assert!(matches!(
            reset_password(&store, &reset, "another password 1").await,
            Err(Error::NotFound("password reset"))
        ));
    }

    #[tokio::test]
    async fn reset_link_expires_after_one_hour() {
        let (store, owner) = crate::testing::setup().await;
        let worker = worker_with_email(&store, &owner, "ada@test.dev").await;
        invite_worker(&store, &owner, worker).await.unwrap();
        let invite_token = token_from_email(&store, "ada@test.dev", "/invite/").await;
        accept_invite(&store, &invite_token, PASSWORD)
            .await
            .unwrap();
        request_password_reset(&store, "ada@test.dev")
            .await
            .unwrap();
        let reset = token_from_email(&store, "ada@test.dev", "/reset/").await;
        sqlx::query("UPDATE link_tokens SET expires_at = ? WHERE token_hash = ?")
            .bind(now() - chrono::Duration::minutes(1))
            .bind(accounts::hash_link_token(&reset))
            .execute(&store.pool)
            .await
            .unwrap();
        assert!(matches!(
            reset_password(&store, &reset, "a brand new password").await,
            Err(Error::NotFound("password reset"))
        ));
    }

    #[tokio::test]
    async fn logout_revokes_the_token() {
        let (store, owner) = crate::testing::setup().await;
        let worker = worker_with_email(&store, &owner, "ada@test.dev").await;
        invite_worker(&store, &owner, worker).await.unwrap();
        let token = token_from_email(&store, "ada@test.dev", "/invite/").await;
        let session = accept_invite(&store, &token, PASSWORD).await.unwrap();
        let actor = authenticate(&store, &session).await.unwrap();
        logout(&store, &actor, &session).await.unwrap();
        assert!(matches!(
            authenticate(&store, &session).await,
            Err(Error::Unauthorized)
        ));
        // A second logout with the same token has nothing to revoke.
        assert!(matches!(
            logout(&store, &actor, &session).await,
            Err(Error::Unauthorized)
        ));
    }

    #[tokio::test]
    async fn logout_refuses_another_users_token() {
        let (store, owner) = crate::testing::setup().await;
        let mine = users::create_token(&store, &owner, owner.user_id, "a", ActorType::User)
            .await
            .unwrap();
        let hr = crate::testing::actor_with(&store, &owner, &[AccessRole::HrAdmin]).await;
        assert!(matches!(
            logout(&store, &hr, &mine).await,
            Err(Error::Unauthorized)
        ));
        assert!(authenticate(&store, &mine).await.is_ok());
    }

    #[tokio::test]
    async fn expired_session_is_unauthorized() {
        let (store, owner) = crate::testing::setup().await;
        let expired = users::create_token_expiring(
            &store,
            &owner,
            owner.user_id,
            "short",
            ActorType::User,
            Some(now() - chrono::Duration::seconds(1)),
        )
        .await
        .unwrap();
        assert!(matches!(
            authenticate(&store, &expired).await,
            Err(Error::Unauthorized)
        ));
        let live = users::create_token_expiring(
            &store,
            &owner,
            owner.user_id,
            "long",
            ActorType::User,
            Some(now() + chrono::Duration::days(1)),
        )
        .await
        .unwrap();
        assert!(authenticate(&store, &live).await.is_ok());
    }

    #[tokio::test]
    async fn last_used_is_written_at_most_once_a_minute() {
        let (store, owner) = crate::testing::setup().await;
        let t = users::create_token(&store, &owner, owner.user_id, "x", ActorType::User)
            .await
            .unwrap();
        authenticate(&store, &t).await.unwrap();
        let first: Option<DateTime<Utc>> =
            sqlx::query_scalar("SELECT last_used_at FROM api_tokens WHERE token_hash = ?")
                .bind(hrms_core::accounts::sha256_hex(&t))
                .fetch_one(&store.pool)
                .await
                .unwrap();
        assert!(first.is_some());
        authenticate(&store, &t).await.unwrap();
        let second: Option<DateTime<Utc>> =
            sqlx::query_scalar("SELECT last_used_at FROM api_tokens WHERE token_hash = ?")
                .bind(hrms_core::accounts::sha256_hex(&t))
                .fetch_one(&store.pool)
                .await
                .unwrap();
        assert_eq!(
            first, second,
            "a second call within a minute does not write"
        );
    }

    #[tokio::test]
    async fn five_bad_passwords_block_even_the_right_one() {
        let (store, owner) = crate::testing::setup().await;
        let worker = worker_with_email(&store, &owner, "ada@test.dev").await;
        invite_worker(&store, &owner, worker).await.unwrap();
        let token = token_from_email(&store, "ada@test.dev", "/invite/").await;
        accept_invite(&store, &token, PASSWORD).await.unwrap();

        for _ in 0..4 {
            assert!(matches!(
                login(&store, "ada@test.dev", "wrong password!", "1.2.3.4").await,
                Err(Error::Unauthorized)
            ));
        }
        // The fifth failure is recorded, and the next attempt is refused without checking.
        assert!(matches!(
            login(&store, "ada@test.dev", "wrong password!", "1.2.3.4").await,
            Err(Error::Unauthorized)
        ));
        assert!(matches!(
            login(&store, "ada@test.dev", PASSWORD, "1.2.3.4").await,
            Err(Error::TooManyRequests(_))
        ));
    }

    #[tokio::test]
    async fn a_success_clears_that_emails_failures() {
        let (store, owner) = crate::testing::setup().await;
        let worker = worker_with_email(&store, &owner, "ada@test.dev").await;
        invite_worker(&store, &owner, worker).await.unwrap();
        let token = token_from_email(&store, "ada@test.dev", "/invite/").await;
        accept_invite(&store, &token, PASSWORD).await.unwrap();
        for _ in 0..4 {
            let _ = login(&store, "ada@test.dev", "wrong password!", "ip").await;
        }
        login(&store, "ada@test.dev", PASSWORD, "ip").await.unwrap();
        for _ in 0..4 {
            let _ = login(&store, "ada@test.dev", "wrong password!", "ip").await;
        }
        // Four failures since the success: still under the limit.
        assert!(login(&store, "ada@test.dev", PASSWORD, "ip").await.is_ok());
    }

    #[tokio::test]
    async fn an_ip_with_twenty_failures_is_blocked_for_any_email() {
        let (store, owner) = crate::testing::setup().await;
        let worker = worker_with_email(&store, &owner, "ada@test.dev").await;
        invite_worker(&store, &owner, worker).await.unwrap();
        let token = token_from_email(&store, "ada@test.dev", "/invite/").await;
        accept_invite(&store, &token, PASSWORD).await.unwrap();
        for i in 0..20 {
            let _ = login(
                &store,
                &format!("nobody{i}@test.dev"),
                "wrong password!",
                "9.9.9.9",
            )
            .await;
        }
        assert!(matches!(
            login(&store, "ada@test.dev", PASSWORD, "9.9.9.9").await,
            Err(Error::TooManyRequests(_))
        ));
        // Another address is not affected.
        assert!(
            login(&store, "ada@test.dev", PASSWORD, "8.8.8.8")
                .await
                .is_ok()
        );
    }
}
