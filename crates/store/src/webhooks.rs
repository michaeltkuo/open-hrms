//! Webhooks: `emit` (scaffold, WP-300) records events; WP-309 adds subscriptions, fan-out to
//! deliveries and signed HTTP delivery with retries. Keep `emit`'s signature.
//!
//! Sequence: a domain write calls `emit` in its transaction → `fan_out` creates one queued
//! `webhook_deliveries` row per matching active subscription → `deliver_due` POSTs due rows
//! (signed with the subscription secret) and records the outcome. `hrms serve` runs the last two
//! every 15 seconds.
use std::time::Duration;

use chrono::{DateTime, SecondsFormat, Utc};
use hrms_core::auth::{Actor, Permission};
use hrms_core::ids::new_id;
use hrms_core::webhooks::*;
use hrms_core::{Error, Result};
use rand::RngCore;
use uuid::Uuid;

use crate::Store;
use crate::audit;
use crate::db::{Tx, db_err, now};

/// Entity name in the audit log.
const SUB: &str = "webhook_subscription";
/// Columns read for a subscription (never `secret_enc`).
const SUB_COLS: &str = "id, organization_id, url, events, active, created_at, updated_at";
/// Events fanned out per pass.
const FAN_OUT_BATCH: i64 = 200;
/// Deliveries POSTed per pass.
const DELIVER_BATCH: i64 = 50;
/// Per-request timeout for a delivery.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
/// Delivery history rows returned per subscription.
const DELIVERY_LIST_LIMIT: i64 = 200;

/// Records an event (e.g. "shift.claimed") in the caller's transaction. Payload: ids and non-sensitive fields only.
pub async fn emit(
    tx: &mut Tx,
    organization_id: Uuid,
    event: &str,
    payload: serde_json::Value,
) -> Result<()> {
    let payload = serde_json::to_string(&payload).map_err(Error::internal)?;
    sqlx::query(
        "INSERT INTO webhook_events (id, organization_id, event, payload, created_at) VALUES (?, ?, ?, ?, ?)",
    )
    .bind(new_id())
    .bind(organization_id)
    .bind(event)
    .bind(payload)
    .bind(now())
    .execute(&mut **tx)
    .await
    .map_err(db_err)?;
    Ok(())
}

/// Timestamp text used in `next_attempt_at`. Fixed millisecond width so SQL `<=` compares in time order.
fn ts(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Millis, true)
}

/// A fresh signing secret: 32 random bytes as 64 lowercase hex characters.
fn new_secret() -> String {
    let mut bytes = [0u8; 32];
    rand::rng().fill_bytes(&mut bytes);
    hex::encode(bytes)
}

#[derive(sqlx::FromRow)]
struct SubRow {
    id: Uuid,
    organization_id: Uuid,
    url: String,
    events: String,
    active: bool,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl TryFrom<SubRow> for WebhookSubscription {
    type Error = Error;
    fn try_from(r: SubRow) -> Result<Self> {
        let events: Vec<String> = serde_json::from_str(&r.events).map_err(Error::internal)?;
        Ok(WebhookSubscription {
            id: r.id,
            organization_id: r.organization_id,
            url: r.url,
            events,
            active: r.active,
            created_at: r.created_at,
            updated_at: r.updated_at,
        })
    }
}

/// One subscription in the actor's organization. Any other id is `NotFound`.
async fn fetch_subscription<'c, E>(
    exec: E,
    organization_id: Uuid,
    id: Uuid,
) -> Result<WebhookSubscription>
where
    E: sqlx::Executor<'c, Database = sqlx::Sqlite>,
{
    sqlx::query_as::<_, SubRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {SUB_COLS} FROM webhook_subscriptions WHERE organization_id = ? AND id = ?"
    )))
    .bind(organization_id)
    .bind(id)
    .fetch_optional(exec)
    .await
    .map_err(db_err)?
    .ok_or(Error::NotFound(SUB))?
    .try_into()
}

/// Creates a subscription. The secret is generated here, stored encrypted and returned once.
pub async fn create_subscription(
    store: &Store,
    actor: &Actor,
    input: NewWebhookSubscription,
) -> Result<CreatedWebhookSubscription> {
    actor.require(Permission::WebhooksManage)?;
    validate_new_webhook_subscription(&input)?;
    let t = now();
    let sub = WebhookSubscription {
        id: new_id(),
        organization_id: actor.organization_id,
        url: input.url.trim().to_string(),
        events: input.events,
        active: true,
        created_at: t,
        updated_at: t,
    };
    let secret = new_secret();
    let secret_enc = store.crypto.encrypt_str(&secret)?;
    let events_json = serde_json::to_string(&sub.events).map_err(Error::internal)?;
    let mut tx = store.begin().await?;
    sqlx::query(
        "INSERT INTO webhook_subscriptions
         (id, organization_id, url, events, secret_enc, active, created_by, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, 1, ?, ?, ?)",
    )
    .bind(sub.id)
    .bind(sub.organization_id)
    .bind(&sub.url)
    .bind(events_json)
    .bind(secret_enc)
    .bind(actor.user_id)
    .bind(t)
    .bind(t)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    audit::record(
        &mut tx,
        actor,
        "create",
        SUB,
        sub.id,
        None::<&()>,
        Some(&sub),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(CreatedWebhookSubscription {
        subscription: sub,
        secret,
    })
}

/// Subscriptions of the organization, oldest first. Secrets are never included.
pub async fn list_subscriptions(store: &Store, actor: &Actor) -> Result<Vec<WebhookSubscription>> {
    actor.require(Permission::WebhooksManage)?;
    sqlx::query_as::<_, SubRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {SUB_COLS} FROM webhook_subscriptions WHERE organization_id = ?
         ORDER BY created_at, id"
    )))
    .bind(actor.organization_id)
    .fetch_all(&store.pool)
    .await
    .map_err(db_err)?
    .into_iter()
    .map(TryInto::try_into)
    .collect()
}

/// One subscription. Secrets are never included.
pub async fn get_subscription(
    store: &Store,
    actor: &Actor,
    id: Uuid,
) -> Result<WebhookSubscription> {
    actor.require(Permission::WebhooksManage)?;
    fetch_subscription(&store.pool, actor.organization_id, id).await
}

/// Changes url, events and/or active. Omitted fields keep their value.
pub async fn update_subscription(
    store: &Store,
    actor: &Actor,
    id: Uuid,
    input: UpdateWebhookSubscription,
) -> Result<WebhookSubscription> {
    actor.require(Permission::WebhooksManage)?;
    validate_update_webhook_subscription(&input)?;
    let mut tx = store.begin().await?;
    let before = fetch_subscription(&mut *tx, actor.organization_id, id).await?;
    let after = WebhookSubscription {
        url: input
            .url
            .map(|u| u.trim().to_string())
            .unwrap_or(before.url.clone()),
        events: input.events.unwrap_or(before.events.clone()),
        active: input.active.unwrap_or(before.active),
        updated_at: now(),
        ..before.clone()
    };
    let events_json = serde_json::to_string(&after.events).map_err(Error::internal)?;
    sqlx::query(
        "UPDATE webhook_subscriptions SET url = ?, events = ?, active = ?, updated_at = ?
         WHERE organization_id = ? AND id = ?",
    )
    .bind(&after.url)
    .bind(events_json)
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
        SUB,
        id,
        Some(&before),
        Some(&after),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(after)
}

/// Replaces the signing secret. The old secret stops working for new deliveries at once.
pub async fn rotate_secret(
    store: &Store,
    actor: &Actor,
    id: Uuid,
) -> Result<CreatedWebhookSubscription> {
    actor.require(Permission::WebhooksManage)?;
    let mut tx = store.begin().await?;
    let sub = fetch_subscription(&mut *tx, actor.organization_id, id).await?;
    let secret = new_secret();
    let secret_enc = store.crypto.encrypt_str(&secret)?;
    let t = now();
    sqlx::query(
        "UPDATE webhook_subscriptions SET secret_enc = ?, updated_at = ?
         WHERE organization_id = ? AND id = ?",
    )
    .bind(secret_enc)
    .bind(t)
    .bind(actor.organization_id)
    .bind(id)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    let after = WebhookSubscription {
        updated_at: t,
        ..sub.clone()
    };
    audit::record(
        &mut tx,
        actor,
        "rotate_secret",
        SUB,
        id,
        Some(&sub),
        Some(&after),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(CreatedWebhookSubscription {
        subscription: after,
        secret,
    })
}

#[derive(sqlx::FromRow)]
struct DeliveryRow {
    id: Uuid,
    subscription_id: Uuid,
    event_id: Uuid,
    event: String,
    status: String,
    attempts: i64,
    last_status: Option<i64>,
    last_error: Option<String>,
    next_attempt_at: DateTime<Utc>,
    delivered_at: Option<DateTime<Utc>>,
    created_at: DateTime<Utc>,
}

impl TryFrom<DeliveryRow> for WebhookDelivery {
    type Error = Error;
    fn try_from(r: DeliveryRow) -> Result<Self> {
        let status = DeliveryStatus::parse(&r.status)
            .ok_or_else(|| Error::internal(format!("unknown delivery status {}", r.status)))?;
        Ok(WebhookDelivery {
            id: r.id,
            subscription_id: r.subscription_id,
            event_id: r.event_id,
            event: r.event,
            status,
            attempts: r.attempts,
            last_status: r.last_status,
            last_error: r.last_error,
            next_attempt_at: r.next_attempt_at,
            delivered_at: r.delivered_at,
            created_at: r.created_at,
        })
    }
}

/// Delivery history of one subscription, newest first. Shows status only, never payloads or secrets.
pub async fn list_deliveries(
    store: &Store,
    actor: &Actor,
    subscription_id: Uuid,
) -> Result<Vec<WebhookDelivery>> {
    actor.require(Permission::WebhooksManage)?;
    fetch_subscription(&store.pool, actor.organization_id, subscription_id).await?;
    sqlx::query_as::<_, DeliveryRow>(
        "SELECT d.id, d.subscription_id, d.event_id, e.event, d.status, d.attempts, d.last_status,
                d.last_error, d.next_attempt_at, d.delivered_at, d.created_at
         FROM webhook_deliveries d JOIN webhook_events e ON e.id = d.event_id
         WHERE d.organization_id = ? AND d.subscription_id = ?
         ORDER BY d.created_at DESC, d.id DESC
         LIMIT ?",
    )
    .bind(actor.organization_id)
    .bind(subscription_id)
    .bind(DELIVERY_LIST_LIMIT)
    .fetch_all(&store.pool)
    .await
    .map_err(db_err)?
    .into_iter()
    .map(TryInto::try_into)
    .collect()
}

/// Emits `webhook.test` for the organization, so every active subscription that listens to it
/// (including `["*"]`) receives a test delivery. The subscription id must exist.
pub async fn send_test(store: &Store, actor: &Actor, subscription_id: Uuid) -> Result<()> {
    actor.require(Permission::WebhooksManage)?;
    fetch_subscription(&store.pool, actor.organization_id, subscription_id).await?;
    let mut tx = store.begin().await?;
    emit(
        &mut tx,
        actor.organization_id,
        "webhook.test",
        serde_json::json!({ "subscription_id": subscription_id }),
    )
    .await?;
    audit::record(
        &mut tx,
        actor,
        "test",
        SUB,
        subscription_id,
        None::<&()>,
        None::<&()>,
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(())
}

/// Creates a queued delivery for each active subscription in the event's organization whose
/// events match, then marks the event fanned out. Runs in the delivery loop. Returns how many
/// deliveries were created.
pub async fn fan_out(store: &Store) -> Result<usize> {
    let pending: Vec<(Uuid, Uuid, String)> = sqlx::query_as(
        "SELECT id, organization_id, event FROM webhook_events
         WHERE fanned_out_at IS NULL ORDER BY created_at, id LIMIT ?",
    )
    .bind(FAN_OUT_BATCH)
    .fetch_all(&store.pool)
    .await
    .map_err(db_err)?;

    let mut created = 0;
    for (event_id, organization_id, event) in pending {
        let mut tx = store.begin().await?;
        let subs: Vec<(Uuid, String)> = sqlx::query_as(
            "SELECT id, events FROM webhook_subscriptions WHERE organization_id = ? AND active = 1
             ORDER BY created_at, id",
        )
        .bind(organization_id)
        .fetch_all(&mut *tx)
        .await
        .map_err(db_err)?;
        let t = now();
        for (subscription_id, events_json) in subs {
            let filters: Vec<String> = match serde_json::from_str(&events_json) {
                Ok(f) => f,
                Err(e) => {
                    tracing::warn!(subscription = %subscription_id, "bad events list: {e}");
                    continue;
                }
            };
            if !event_matches(&filters, &event) {
                continue;
            }
            sqlx::query(
                "INSERT INTO webhook_deliveries
                 (id, organization_id, subscription_id, event_id, status, attempts, next_attempt_at, created_at)
                 VALUES (?, ?, ?, ?, 'queued', 0, ?, ?)",
            )
            .bind(new_id())
            .bind(organization_id)
            .bind(subscription_id)
            .bind(event_id)
            .bind(ts(t))
            .bind(t)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
            created += 1;
        }
        sqlx::query("UPDATE webhook_events SET fanned_out_at = ? WHERE id = ?")
            .bind(t)
            .bind(event_id)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        tx.commit().await.map_err(db_err)?;
    }
    Ok(created)
}

/// The HTTP client used for deliveries: 10 second timeout, redirects not followed (so the signed
/// request never reaches a host the subscriber did not configure).
pub fn delivery_client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(REQUEST_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(Error::internal)
}

#[derive(sqlx::FromRow)]
struct DueRow {
    delivery_id: Uuid,
    attempts: i64,
    url: String,
    secret_enc: Vec<u8>,
    event_id: Uuid,
    event: String,
    payload: String,
    event_created_at: DateTime<Utc>,
}

/// POSTs one signed delivery. `Ok(status)` is any HTTP response; `Err` is a transport or setup failure.
async fn send_delivery(
    store: &Store,
    client: &reqwest::Client,
    row: &DueRow,
) -> std::result::Result<u16, String> {
    let secret = store
        .crypto
        .decrypt_str(&row.secret_enc)
        .map_err(|e| e.to_string())?;
    let payload: serde_json::Value =
        serde_json::from_str(&row.payload).map_err(|e| e.to_string())?;
    let body = delivery_body(row.event_id, &row.event, row.event_created_at, &payload)
        .map_err(|e| e.to_string())?;
    let signature = sign(secret.as_bytes(), &body);
    let resp = client
        .post(&row.url)
        .timeout(REQUEST_TIMEOUT)
        .header("Content-Type", "application/json")
        .header("X-HRMS-Event", &row.event)
        .header("X-HRMS-Delivery", row.delivery_id.to_string())
        .header("X-HRMS-Signature", signature)
        .body(body)
        .send()
        .await
        .map_err(|e| e.to_string())?;
    Ok(resp.status().as_u16())
}

/// Attempts up to 50 queued deliveries whose `next_attempt_at` has passed, for active subscriptions.
/// 2xx marks the delivery `delivered`. Anything else adds an attempt: it is retried after
/// 2^attempts minutes, and becomes `failed` after 8 attempts. Returns how many were attempted.
pub async fn deliver_due(store: &Store, client: &reqwest::Client) -> Result<usize> {
    let due: Vec<DueRow> = sqlx::query_as(
        "SELECT d.id AS delivery_id, d.attempts, s.url, s.secret_enc,
                e.id AS event_id, e.event, e.payload, e.created_at AS event_created_at
         FROM webhook_deliveries d
         JOIN webhook_subscriptions s ON s.id = d.subscription_id
         JOIN webhook_events e ON e.id = d.event_id
         WHERE d.status = 'queued' AND s.active = 1 AND d.next_attempt_at <= ?
         ORDER BY d.next_attempt_at, d.id
         LIMIT ?",
    )
    .bind(ts(now()))
    .bind(DELIVER_BATCH)
    .fetch_all(&store.pool)
    .await
    .map_err(db_err)?;

    let attempted = due.len();
    for row in due {
        let t = now();
        let attempts = row.attempts + 1;
        let outcome = send_delivery(store, client, &row).await;
        let (status, last_status, last_error, next_attempt_at, delivered_at) = match outcome {
            Ok(code) if (200..300).contains(&code) => (
                DeliveryStatus::Delivered,
                Some(i64::from(code)),
                None,
                t,
                Some(t),
            ),
            other => {
                let (code, error) = match other {
                    Ok(code) => (Some(i64::from(code)), format!("HTTP {code}")),
                    Err(e) => (None, e),
                };
                tracing::warn!(delivery = %row.delivery_id, attempts, "webhook delivery failed: {error}");
                if attempts >= MAX_ATTEMPTS {
                    (DeliveryStatus::Failed, code, Some(error), t, None)
                } else {
                    (
                        DeliveryStatus::Queued,
                        code,
                        Some(error),
                        t + retry_delay(attempts),
                        None,
                    )
                }
            }
        };
        sqlx::query(
            "UPDATE webhook_deliveries
             SET status = ?, attempts = ?, last_status = ?, last_error = ?, next_attempt_at = ?, delivered_at = ?
             WHERE id = ?",
        )
        .bind(status.as_str())
        .bind(attempts)
        .bind(last_status)
        .bind(last_error)
        .bind(ts(next_attempt_at))
        .bind(delivered_at)
        .bind(row.delivery_id)
        .execute(&store.pool)
        .await
        .map_err(db_err)?;
    }
    Ok(attempted)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{actor_with, bootstrap, setup};
    use crate::users::{authenticate, create_token};
    use hrms_core::auth::{AccessRole, ActorType};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// A request the test receiver got: lowercase header names, raw body.
    struct Captured {
        headers: Vec<(String, String)>,
        body: Vec<u8>,
    }

    impl Captured {
        fn header(&self, name: &str) -> String {
            self.headers
                .iter()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.clone())
                .unwrap_or_default()
        }
    }

    /// Starts a loopback HTTP server that answers every request with `status` and reports each
    /// request on the returned channel. Returns the URL to subscribe to.
    async fn receiver(status: u16) -> (String, tokio::sync::mpsc::UnboundedReceiver<Captured>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let tx = tx.clone();
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let mut chunk = [0u8; 1024];
                    let header_end = loop {
                        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            break pos + 4;
                        }
                        let n = sock.read(&mut chunk).await.unwrap_or(0);
                        if n == 0 {
                            return;
                        }
                        buf.extend_from_slice(&chunk[..n]);
                    };
                    let head = String::from_utf8_lossy(&buf[..header_end]).to_string();
                    let headers: Vec<(String, String)> = head
                        .lines()
                        .skip(1)
                        .filter_map(|l| l.split_once(':'))
                        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string()))
                        .collect();
                    let len: usize = headers
                        .iter()
                        .find(|(k, _)| k == "content-length")
                        .and_then(|(_, v)| v.parse().ok())
                        .unwrap_or(0);
                    while buf.len() < header_end + len {
                        let n = sock.read(&mut chunk).await.unwrap_or(0);
                        if n == 0 {
                            break;
                        }
                        buf.extend_from_slice(&chunk[..n]);
                    }
                    let end = (header_end + len).min(buf.len());
                    let _ = tx.send(Captured {
                        headers,
                        body: buf[header_end..end].to_vec(),
                    });
                    let resp = format!(
                        "HTTP/1.1 {status} Test\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                    let _ = sock.shutdown().await;
                });
            }
        });
        (format!("http://127.0.0.1:{}/hook", addr.port()), rx)
    }

    async fn agent_actor(store: &Store, owner: &Actor) -> Actor {
        let t = create_token(store, owner, owner.user_id, "agent", ActorType::Agent)
            .await
            .unwrap();
        authenticate(store, &t).await.unwrap()
    }

    fn sub_input(url: &str, events: &[&str]) -> NewWebhookSubscription {
        NewWebhookSubscription {
            url: url.into(),
            events: events.iter().map(|e| (*e).into()).collect(),
        }
    }

    /// Creates an active subscription and returns its id and secret.
    async fn subscribe(store: &Store, owner: &Actor, url: &str, events: &[&str]) -> (Uuid, String) {
        let created = create_subscription(store, owner, sub_input(url, events))
            .await
            .unwrap();
        (created.subscription.id, created.secret)
    }

    async fn emit_event(store: &Store, org: Uuid, event: &str, payload: serde_json::Value) {
        let mut tx = store.begin().await.unwrap();
        emit(&mut tx, org, event, payload).await.unwrap();
        tx.commit().await.unwrap();
    }

    async fn delivery_status(
        store: &Store,
        sub: Uuid,
    ) -> (String, i64, Option<i64>, Option<String>) {
        sqlx::query_as(
            "SELECT status, attempts, last_status, last_error FROM webhook_deliveries WHERE subscription_id = ?",
        )
        .bind(sub)
        .fetch_one(&store.pool)
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn create_returns_secret_once_and_never_stores_it_in_plaintext() {
        let (store, owner) = setup().await;
        let created = create_subscription(
            &store,
            &owner,
            sub_input("https://hooks.example.com/hrms", &["shift.claimed"]),
        )
        .await
        .unwrap();
        assert_eq!(created.secret.len(), 64);
        assert!(created.secret.bytes().all(|b| b.is_ascii_hexdigit()));
        assert!(created.subscription.active);

        let got = get_subscription(&store, &owner, created.subscription.id)
            .await
            .unwrap();
        assert_eq!(got.url, "https://hooks.example.com/hrms");
        assert_eq!(got.events, vec!["shift.claimed".to_string()]);
        assert_eq!(list_subscriptions(&store, &owner).await.unwrap().len(), 1);

        let enc: Vec<u8> =
            sqlx::query_scalar("SELECT secret_enc FROM webhook_subscriptions WHERE id = ?")
                .bind(created.subscription.id)
                .fetch_one(&store.pool)
                .await
                .unwrap();
        assert_ne!(enc, created.secret.as_bytes());
        assert_eq!(store.crypto.decrypt_str(&enc).unwrap(), created.secret);

        let audit_after: String = sqlx::query_scalar(
            "SELECT after_json FROM audit_log WHERE entity_type = 'webhook_subscription' AND action = 'create'",
        )
        .fetch_one(&store.pool)
        .await
        .unwrap();
        assert!(!audit_after.contains(&created.secret));
    }

    #[tokio::test]
    async fn agents_and_other_roles_are_forbidden() {
        let (store, owner) = setup().await;
        let agent = agent_actor(&store, &owner).await;
        let employee = actor_with(&store, &owner, &[AccessRole::Employee]).await;
        let (sub, _) = subscribe(&store, &owner, "https://a.example.com/h", &["*"]).await;
        for actor in [&agent, &employee] {
            assert!(matches!(
                create_subscription(&store, actor, sub_input("https://a.example.com/h", &["*"]))
                    .await,
                Err(Error::Forbidden(_))
            ));
            assert!(matches!(
                list_subscriptions(&store, actor).await,
                Err(Error::Forbidden(_))
            ));
            assert!(matches!(
                rotate_secret(&store, actor, sub).await,
                Err(Error::Forbidden(_))
            ));
            assert!(matches!(
                list_deliveries(&store, actor, sub).await,
                Err(Error::Forbidden(_))
            ));
        }
    }

    #[tokio::test]
    async fn invalid_input_is_a_validation_error() {
        let (store, owner) = setup().await;
        for input in [
            sub_input("ftp://files.example.com/x", &["*"]),
            sub_input("http://example.com/x", &["*"]),
            sub_input("https://a.example.com", &[]),
            sub_input("https://a.example.com", &["Bad Name"]),
        ] {
            assert!(matches!(
                create_subscription(&store, &owner, input).await,
                Err(Error::Validation(_))
            ));
        }
        let (sub, _) = subscribe(&store, &owner, "https://a.example.com/h", &["*"]).await;
        let bad = UpdateWebhookSubscription {
            url: Some("ftp://x".into()),
            ..Default::default()
        };
        assert!(matches!(
            update_subscription(&store, &owner, sub, bad).await,
            Err(Error::Validation(_))
        ));
    }

    #[tokio::test]
    async fn update_changes_only_given_fields_and_is_audited() {
        let (store, owner) = setup().await;
        let (sub, _) = subscribe(&store, &owner, "https://a.example.com/h", &["*"]).await;
        let updated = update_subscription(
            &store,
            &owner,
            sub,
            UpdateWebhookSubscription {
                active: Some(false),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert!(!updated.active);
        assert_eq!(updated.url, "https://a.example.com/h");
        assert_eq!(updated.events, vec!["*".to_string()]);
        let audited: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM audit_log WHERE action = 'update' AND entity_type = 'webhook_subscription'",
        )
        .fetch_one(&store.pool)
        .await
        .unwrap();
        assert_eq!(audited, 1);
    }

    #[tokio::test]
    async fn rotate_secret_replaces_the_secret() {
        let (store, owner) = setup().await;
        let (sub, old) = subscribe(&store, &owner, "https://a.example.com/h", &["*"]).await;
        let rotated = rotate_secret(&store, &owner, sub).await.unwrap();
        assert_ne!(rotated.secret, old);
        assert_eq!(rotated.subscription.id, sub);
        let enc: Vec<u8> =
            sqlx::query_scalar("SELECT secret_enc FROM webhook_subscriptions WHERE id = ?")
                .bind(sub)
                .fetch_one(&store.pool)
                .await
                .unwrap();
        assert_eq!(store.crypto.decrypt_str(&enc).unwrap(), rotated.secret);
    }

    #[tokio::test]
    async fn other_organizations_cannot_see_or_change_subscriptions() {
        let (store, owner) = setup().await;
        let b = bootstrap(&store).await;
        let other = authenticate(&store, &b.token).await.unwrap();
        let (sub, _) = subscribe(&store, &owner, "https://a.example.com/h", &["*"]).await;
        assert!(list_subscriptions(&store, &other).await.unwrap().is_empty());
        assert!(matches!(
            get_subscription(&store, &other, sub).await,
            Err(Error::NotFound(_))
        ));
        assert!(matches!(
            update_subscription(&store, &other, sub, UpdateWebhookSubscription::default()).await,
            Err(Error::NotFound(_))
        ));
        assert!(matches!(
            rotate_secret(&store, &other, sub).await,
            Err(Error::NotFound(_))
        ));
        assert!(matches!(
            list_deliveries(&store, &other, sub).await,
            Err(Error::NotFound(_))
        ));
        assert!(matches!(
            send_test(&store, &other, sub).await,
            Err(Error::NotFound(_))
        ));
    }

    #[tokio::test]
    async fn fan_out_matches_wildcard_and_exact_names_and_skips_inactive() {
        let (store, owner) = setup().await;
        let (all, _) = subscribe(&store, &owner, "https://all.example.com/h", &["*"]).await;
        let (exact, _) = subscribe(
            &store,
            &owner,
            "https://ex.example.com/h",
            &["shift.claimed"],
        )
        .await;
        let (off, _) = subscribe(&store, &owner, "https://off.example.com/h", &["*"]).await;
        update_subscription(
            &store,
            &owner,
            off,
            UpdateWebhookSubscription {
                active: Some(false),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        // A subscription in another organization must not receive this organization's events.
        let b = bootstrap(&store).await;
        let other = authenticate(&store, &b.token).await.unwrap();
        let (other_sub, _) = subscribe(&store, &other, "https://other.example.com/h", &["*"]).await;

        emit_event(
            &store,
            owner.organization_id,
            "shift.claimed",
            serde_json::json!({"shift_id": "s1"}),
        )
        .await;
        assert_eq!(fan_out(&store).await.unwrap(), 2);
        assert_eq!(delivery_status(&store, all).await.0, "queued");
        assert_eq!(delivery_status(&store, exact).await.0, "queued");
        for sub in [off, other_sub] {
            let rows: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM webhook_deliveries WHERE subscription_id = ?",
            )
            .bind(sub)
            .fetch_one(&store.pool)
            .await
            .unwrap();
            assert_eq!(rows, 0);
        }

        // A second pass does nothing: the event is already fanned out.
        assert_eq!(fan_out(&store).await.unwrap(), 0);

        emit_event(
            &store,
            owner.organization_id,
            "shift.updated",
            serde_json::json!({}),
        )
        .await;
        assert_eq!(fan_out(&store).await.unwrap(), 1);
    }

    #[tokio::test]
    async fn signed_delivery_reaches_the_receiver_with_valid_signature() {
        let (store, owner) = setup().await;
        let (url, mut rx) = receiver(200).await;
        let (sub, secret) = subscribe(&store, &owner, &url, &["shift.claimed"]).await;
        emit_event(
            &store,
            owner.organization_id,
            "shift.claimed",
            serde_json::json!({"shift_id": "s1"}),
        )
        .await;
        fan_out(&store).await.unwrap();

        let client = delivery_client().unwrap();
        assert_eq!(deliver_due(&store, &client).await.unwrap(), 1);
        let got = rx.recv().await.unwrap();
        assert_eq!(got.header("x-hrms-event"), "shift.claimed");
        assert_eq!(got.header("content-type"), "application/json");
        assert_eq!(
            got.header("x-hrms-signature"),
            sign(secret.as_bytes(), &got.body)
        );
        let body: serde_json::Value = serde_json::from_slice(&got.body).unwrap();
        assert_eq!(body["event"], "shift.claimed");
        assert_eq!(body["data"]["shift_id"], "s1");
        let delivery_id: Uuid =
            sqlx::query_scalar("SELECT id FROM webhook_deliveries WHERE subscription_id = ?")
                .bind(sub)
                .fetch_one(&store.pool)
                .await
                .unwrap();
        assert_eq!(got.header("x-hrms-delivery"), delivery_id.to_string());

        let (status, attempts, last_status, last_error) = delivery_status(&store, sub).await;
        assert_eq!(
            (status.as_str(), attempts, last_status),
            ("delivered", 1, Some(200))
        );
        assert!(last_error.is_none());
        // Delivered rows are not sent again.
        assert_eq!(deliver_due(&store, &client).await.unwrap(), 0);
    }

    #[tokio::test]
    async fn server_error_schedules_a_retry() {
        let (store, owner) = setup().await;
        let (url, _rx) = receiver(500).await;
        let (sub, _) = subscribe(&store, &owner, &url, &["*"]).await;
        emit_event(
            &store,
            owner.organization_id,
            "shift.claimed",
            serde_json::json!({}),
        )
        .await;
        fan_out(&store).await.unwrap();
        let client = delivery_client().unwrap();
        assert_eq!(deliver_due(&store, &client).await.unwrap(), 1);

        let (status, attempts, last_status, last_error) = delivery_status(&store, sub).await;
        assert_eq!(status, "queued");
        assert_eq!(attempts, 1);
        assert_eq!(last_status, Some(500));
        assert_eq!(last_error.as_deref(), Some("HTTP 500"));
        let next: String = sqlx::query_scalar(
            "SELECT next_attempt_at FROM webhook_deliveries WHERE subscription_id = ?",
        )
        .bind(sub)
        .fetch_one(&store.pool)
        .await
        .unwrap();
        let next: DateTime<Utc> = next.parse().unwrap();
        assert!(next > now() + chrono::Duration::minutes(1));
        // Not due yet, so nothing is attempted.
        assert_eq!(deliver_due(&store, &client).await.unwrap(), 0);
    }

    #[tokio::test]
    async fn eight_failures_mark_the_delivery_failed() {
        let (store, owner) = setup().await;
        // Port 1 refuses connections, so every attempt fails at the transport level.
        let (sub, _) = subscribe(&store, &owner, "http://127.0.0.1:1/hook", &["*"]).await;
        emit_event(
            &store,
            owner.organization_id,
            "shift.claimed",
            serde_json::json!({}),
        )
        .await;
        fan_out(&store).await.unwrap();
        let client = delivery_client().unwrap();

        for attempt in 1..=MAX_ATTEMPTS {
            // Make the retry due now instead of waiting out the real backoff.
            sqlx::query("UPDATE webhook_deliveries SET next_attempt_at = '2000-01-01T00:00:00.000Z' WHERE subscription_id = ?")
                .bind(sub)
                .execute(&store.pool)
                .await
                .unwrap();
            assert_eq!(deliver_due(&store, &client).await.unwrap(), 1);
            let (status, attempts, last_status, last_error) = delivery_status(&store, sub).await;
            assert_eq!(attempts, attempt);
            assert_eq!(last_status, None);
            assert!(last_error.is_some());
            let want = if attempt == MAX_ATTEMPTS {
                "failed"
            } else {
                "queued"
            };
            assert_eq!(status, want, "after attempt {attempt}");
        }
        // A failed delivery is never attempted again.
        sqlx::query("UPDATE webhook_deliveries SET next_attempt_at = '2000-01-01T00:00:00.000Z' WHERE subscription_id = ?")
            .bind(sub)
            .execute(&store.pool)
            .await
            .unwrap();
        assert_eq!(deliver_due(&store, &client).await.unwrap(), 0);
    }

    #[tokio::test]
    async fn deliveries_list_shows_status_for_the_subscription() {
        let (store, owner) = setup().await;
        let (url, _rx) = receiver(204).await;
        let (sub, _) = subscribe(&store, &owner, &url, &["*"]).await;
        emit_event(
            &store,
            owner.organization_id,
            "shift.claimed",
            serde_json::json!({"x": 1}),
        )
        .await;
        fan_out(&store).await.unwrap();
        deliver_due(&store, &delivery_client().unwrap())
            .await
            .unwrap();

        let list = list_deliveries(&store, &owner, sub).await.unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].status, DeliveryStatus::Delivered);
        assert_eq!(list[0].event, "shift.claimed");
        assert_eq!(list[0].last_status, Some(204));
        assert!(list[0].delivered_at.is_some());
    }

    #[tokio::test]
    async fn test_event_reaches_matching_subscriptions() {
        let (store, owner) = setup().await;
        let (sub, _) =
            subscribe(&store, &owner, "https://a.example.com/h", &["webhook.test"]).await;
        send_test(&store, &owner, sub).await.unwrap();
        assert_eq!(fan_out(&store).await.unwrap(), 1);
        let event: String = sqlx::query_scalar("SELECT event FROM webhook_events")
            .fetch_one(&store.pool)
            .await
            .unwrap();
        assert_eq!(event, "webhook.test");
    }
}
