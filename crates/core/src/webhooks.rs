//! Webhook subscriptions and signed delivery (WP-309, v0.3–v0.5 design §Webhooks).
//!
//! Pure rules only: entity types, input validation, event matching, the retry schedule and the
//! request signature. Storage, fan-out and HTTP delivery live in `hrms_store::webhooks`.
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::validate::Validator;
use crate::{Error, Result};

/// Longest accepted subscription URL, in characters.
pub const MAX_URL_LEN: usize = 2000;
/// Most event names one subscription may list.
pub const MAX_EVENTS: usize = 50;
/// Longest event name, in characters.
pub const MAX_EVENT_LEN: usize = 64;
/// The wildcard event filter: matches every event.
pub const WILDCARD: &str = "*";

/// A place that receives events: an `https://` URL (or `http://` on localhost for testing).
/// The secret is never part of this struct; it is returned only by create and rotate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebhookSubscription {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub url: String,
    /// Event names such as `shift.claimed`, or `["*"]` for every event.
    pub events: Vec<String>,
    pub active: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// A subscription returned once, on create or secret rotation, together with its signing secret
/// (64 hex characters). Later reads never include the secret.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreatedWebhookSubscription {
    #[serde(flatten)]
    pub subscription: WebhookSubscription,
    pub secret: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewWebhookSubscription {
    pub url: String,
    pub events: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct UpdateWebhookSubscription {
    pub url: Option<String>,
    pub events: Option<Vec<String>>,
    pub active: Option<bool>,
}

/// Lifecycle of one delivery of one event to one subscription.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryStatus {
    Queued,
    Delivered,
    Failed,
}

impl DeliveryStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            DeliveryStatus::Queued => "queued",
            DeliveryStatus::Delivered => "delivered",
            DeliveryStatus::Failed => "failed",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "queued" => Some(DeliveryStatus::Queued),
            "delivered" => Some(DeliveryStatus::Delivered),
            "failed" => Some(DeliveryStatus::Failed),
            _ => None,
        }
    }
}

/// One delivery attempt history row. Shows status only; never the payload or the secret.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebhookDelivery {
    pub id: Uuid,
    pub subscription_id: Uuid,
    pub event_id: Uuid,
    pub event: String,
    pub status: DeliveryStatus,
    pub attempts: i64,
    /// HTTP status of the last attempt; absent when the request never got a response.
    pub last_status: Option<i64>,
    pub last_error: Option<String>,
    pub next_attempt_at: DateTime<Utc>,
    pub delivered_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

/// Failed attempts after which a delivery is marked `failed` and not retried.
pub const MAX_ATTEMPTS: i64 = 8;

/// Wait before the next attempt, after `attempts` failed attempts: 2^attempts minutes.
pub fn retry_delay(attempts: i64) -> Duration {
    let exp = attempts.clamp(0, 30) as u32;
    Duration::minutes(1_i64 << exp)
}

/// True when a subscription listing `events` should receive `event`.
/// `["*"]` matches everything; otherwise the name must match exactly.
pub fn event_matches(events: &[String], event: &str) -> bool {
    events.iter().any(|e| e == WILDCARD || e == event)
}

/// `X-HRMS-Signature` value: `sha256=` followed by the lowercase hex HMAC-SHA256 of `body`
/// under `secret`. Receivers recompute this over the raw request body and compare.
pub fn sign(secret: &[u8], body: &[u8]) -> String {
    format!("sha256={}", to_hex(&hmac_sha256(secret, body)))
}

/// Lowercase hex of `bytes` (core has no `hex` dependency).
fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// HMAC-SHA256 (RFC 2104) built on the `sha2` crate that core already depends on.
fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    const BLOCK: usize = 64;
    let mut k = [0u8; BLOCK];
    if key.len() > BLOCK {
        k[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    inner.update(k.map(|b| b ^ 0x36));
    inner.update(message);
    let inner = inner.finalize();
    let mut outer = Sha256::new();
    outer.update(k.map(|b| b ^ 0x5c));
    outer.update(inner);
    outer.finalize().into()
}

/// Accepts `https://host…`, or `http://localhost` / `http://127.0.0.1` (for testing receivers).
pub fn is_valid_webhook_url(s: &str) -> bool {
    if s.len() > MAX_URL_LEN || s.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return false;
    }
    let local = ["http://localhost", "http://127.0.0.1"]
        .iter()
        .any(|prefix| {
            s.strip_prefix(prefix).is_some_and(|rest| {
                matches!(rest.chars().next(), None | Some('/' | ':' | '?' | '#'))
            })
        });
    if local {
        return true;
    }
    s.strip_prefix("https://").is_some_and(|rest| {
        rest.split(['/', '?', '#'])
            .next()
            .is_some_and(|host| !host.is_empty())
    })
}

/// Event names are lowercase letters, digits, `_` and `.`, 1 to 64 characters.
fn is_valid_event_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= MAX_EVENT_LEN
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'.')
}

/// Checks the event list: 1 to 50 names, or exactly `["*"]`.
fn validate_events(v: &mut Validator, field: &str, events: &[String]) {
    if events.is_empty() {
        v.error(field, "must list at least one event");
        return;
    }
    if events.len() > MAX_EVENTS {
        v.error(field, "must list at most 50 events");
        return;
    }
    if events.iter().any(|e| e == WILDCARD) {
        if events.len() == 1 {
            return;
        }
        v.error(field, "\"*\" cannot be combined with other events");
        return;
    }
    if events.iter().any(|e| !is_valid_event_name(e)) {
        v.error(
            field,
            "event names use lowercase letters, digits, '_' and '.' (max 64 characters)",
        );
    }
}

fn validate_url(v: &mut Validator, field: &str, url: &str) {
    v.check(
        is_valid_webhook_url(url),
        field,
        "must be an https:// URL (http:// is allowed only for localhost or 127.0.0.1), at most 2000 characters",
    );
}

pub fn validate_new_webhook_subscription(input: &NewWebhookSubscription) -> Result<()> {
    let mut v = Validator::new();
    validate_url(&mut v, "url", &input.url);
    validate_events(&mut v, "events", &input.events);
    v.finish()
}

pub fn validate_update_webhook_subscription(input: &UpdateWebhookSubscription) -> Result<()> {
    let mut v = Validator::new();
    if let Some(url) = &input.url {
        validate_url(&mut v, "url", url);
    }
    if let Some(events) = &input.events {
        validate_events(&mut v, "events", events);
    }
    v.finish()
}

/// Builds the JSON body POSTed to a subscriber. `payload` is the stored event payload string.
pub fn delivery_body(
    event_id: Uuid,
    event: &str,
    created_at: DateTime<Utc>,
    payload: &serde_json::Value,
) -> Result<Vec<u8>> {
    let body = serde_json::json!({
        "id": event_id,
        "event": event,
        "created_at": created_at,
        "data": payload,
    });
    serde_json::to_vec(&body).map_err(Error::internal)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn new_sub(url: &str, events: &[&str]) -> NewWebhookSubscription {
        NewWebhookSubscription {
            url: url.into(),
            events: events.iter().map(|e| (*e).into()).collect(),
        }
    }

    #[test]
    fn url_rules() {
        let cases = [
            ("https://hooks.example.com/hrms", true),
            ("https://hooks.example.com", true),
            ("http://localhost:8080/x", true),
            ("http://127.0.0.1/x", true),
            ("http://localhost", true),
            ("http://example.com/x", false),
            ("ftp://example.com/x", false),
            ("https://", false),
            ("https:///path", false),
            ("http://localhost.evil.com", false),
            ("https://exa mple.com", false),
            ("", false),
        ];
        for (url, ok) in cases {
            assert_eq!(is_valid_webhook_url(url), ok, "{url}");
        }
        let long = format!("https://example.com/{}", "a".repeat(MAX_URL_LEN));
        assert!(!is_valid_webhook_url(&long));
    }

    #[test]
    fn validation_table() {
        let ok = [
            new_sub("https://a.example.com", &["*"]),
            new_sub(
                "https://a.example.com",
                &["shift.claimed", "time_entry.created"],
            ),
        ];
        for input in &ok {
            assert!(
                validate_new_webhook_subscription(input).is_ok(),
                "{input:?}"
            );
        }
        let bad_events = [
            new_sub("https://a.example.com", &[]),
            new_sub("https://a.example.com", &["*", "shift.claimed"]),
            new_sub("https://a.example.com", &["Shift.Claimed"]),
            new_sub("https://a.example.com", &["has space"]),
            new_sub("https://a.example.com", &[""]),
        ];
        for input in &bad_events {
            match validate_new_webhook_subscription(input) {
                Err(Error::Validation(f)) => assert_eq!(f[0].field, "events", "{input:?}"),
                other => panic!("expected events error for {input:?}, got {other:?}"),
            }
        }
        let too_many: Vec<String> = (0..=MAX_EVENTS).map(|i| format!("e.{i}")).collect();
        assert!(
            validate_new_webhook_subscription(&NewWebhookSubscription {
                url: "https://a.example.com".into(),
                events: too_many,
            })
            .is_err()
        );
        match validate_new_webhook_subscription(&new_sub("ftp://a.example.com", &["*"])) {
            Err(Error::Validation(f)) => assert_eq!(f[0].field, "url"),
            other => panic!("expected url error, got {other:?}"),
        }
    }

    #[test]
    fn update_validates_only_provided_fields() {
        assert!(
            validate_update_webhook_subscription(&UpdateWebhookSubscription::default()).is_ok()
        );
        let active_only = UpdateWebhookSubscription {
            active: Some(false),
            ..Default::default()
        };
        assert!(validate_update_webhook_subscription(&active_only).is_ok());
        let bad_url = UpdateWebhookSubscription {
            url: Some("ftp://x.example.com".into()),
            ..Default::default()
        };
        assert!(validate_update_webhook_subscription(&bad_url).is_err());
        let empty_events = UpdateWebhookSubscription {
            events: Some(vec![]),
            ..Default::default()
        };
        assert!(validate_update_webhook_subscription(&empty_events).is_err());
    }

    #[test]
    fn event_matching() {
        let all = vec!["*".to_string()];
        assert!(event_matches(&all, "shift.claimed"));
        assert!(event_matches(&all, "webhook.test"));
        let exact = vec!["shift.claimed".to_string()];
        assert!(event_matches(&exact, "shift.claimed"));
        assert!(!event_matches(&exact, "shift.claimed.extra"));
        assert!(!event_matches(&exact, "shift"));
        assert!(!event_matches(&[], "shift.claimed"));
    }

    #[test]
    fn retry_delay_doubles_in_minutes() {
        assert_eq!(retry_delay(1), Duration::minutes(2));
        assert_eq!(retry_delay(2), Duration::minutes(4));
        assert_eq!(retry_delay(3), Duration::minutes(8));
        assert_eq!(retry_delay(7), Duration::minutes(128));
        assert_eq!(MAX_ATTEMPTS, 8);
    }

    #[test]
    fn delivery_status_round_trips() {
        for s in [
            DeliveryStatus::Queued,
            DeliveryStatus::Delivered,
            DeliveryStatus::Failed,
        ] {
            assert_eq!(DeliveryStatus::parse(s.as_str()), Some(s));
        }
        assert_eq!(DeliveryStatus::parse("nope"), None);
    }

    /// RFC 4231 test case 1 (HMAC-SHA-256).
    #[test]
    fn sign_matches_rfc4231_vector() {
        let key = [0x0bu8; 20];
        assert_eq!(
            to_hex(&hmac_sha256(&key, b"Hi There")),
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
        );
        assert_eq!(
            sign(&key, b"Hi There"),
            "sha256=b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
        );
    }

    /// RFC 4231 test case 6: a key longer than the block size is hashed first.
    #[test]
    fn sign_handles_long_keys() {
        let key = [0xaau8; 131];
        assert_eq!(
            to_hex(&hmac_sha256(
                &key,
                b"Test Using Larger Than Block-Size Key - Hash Key First"
            )),
            "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
        );
    }

    #[test]
    fn delivery_body_has_expected_shape() {
        let id = Uuid::nil();
        let at = Utc::now();
        let body = delivery_body(
            id,
            "shift.claimed",
            at,
            &serde_json::json!({"shift_id": "x"}),
        )
        .unwrap();
        let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(v["event"], "shift.claimed");
        assert_eq!(v["data"]["shift_id"], "x");
        assert!(v["created_at"].is_string());
        assert_eq!(v["id"], id.to_string());
    }
}
