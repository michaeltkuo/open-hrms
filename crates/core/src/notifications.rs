//! Notifications and the email outbox (v0.2; WP-202). See `docs/engineering/v0.2-design.md`.
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Offset pagination for list endpoints. `limit` is clamped to 1..=100 and `offset` to 0 or more.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Page {
    pub limit: i64,
    pub offset: i64,
}

impl Default for Page {
    fn default() -> Self {
        Page {
            limit: 50,
            offset: 0,
        }
    }
}

impl Page {
    /// Builds a page from optional query values, applying the defaults and clamps.
    pub fn new(limit: Option<i64>, offset: Option<i64>) -> Self {
        Page {
            limit: limit.unwrap_or(50).clamp(1, 100),
            offset: offset.unwrap_or(0).max(0),
        }
    }
}

/// Delivery state of an outbox email. Stored as TEXT with a CHECK constraint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EmailStatus {
    /// Waiting for the mail loop.
    Queued,
    /// Handed to the transport.
    Sent,
    /// Gave up after the maximum number of attempts.
    Failed,
}

impl EmailStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            EmailStatus::Queued => "queued",
            EmailStatus::Sent => "sent",
            EmailStatus::Failed => "failed",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "queued" => EmailStatus::Queued,
            "sent" => EmailStatus::Sent,
            "failed" => EmailStatus::Failed,
            _ => return None,
        })
    }
}

/// An outbox row as the admin view shows it. The body is never included.
#[derive(Debug, Clone, Serialize)]
pub struct EmailOutboxItem {
    pub id: Uuid,
    pub to: String,
    pub subject: String,
    pub status: EmailStatus,
    pub attempts: i64,
    pub last_error: Option<String>,
    pub created_at: DateTime<Utc>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_defaults_and_clamps() {
        let cases = [
            (None, None, 50, 0),
            (Some(0), None, 1, 0),
            (Some(500), None, 100, 0),
            (Some(10), Some(-5), 10, 0),
            (Some(10), Some(20), 10, 20),
        ];
        for (limit, offset, want_limit, want_offset) in cases {
            let p = Page::new(limit, offset);
            assert_eq!(
                (p.limit, p.offset),
                (want_limit, want_offset),
                "{limit:?} {offset:?}"
            );
        }
        assert_eq!(Page::default(), Page::new(None, None));
    }

    #[test]
    fn email_status_round_trips() {
        for s in [EmailStatus::Queued, EmailStatus::Sent, EmailStatus::Failed] {
            assert_eq!(EmailStatus::parse(s.as_str()), Some(s));
        }
        assert_eq!(EmailStatus::parse("bounced"), None);
        assert_eq!(EmailStatus::parse("Failed"), None);
    }
}

/// An in-app notification for one user.
#[derive(Debug, Clone, Serialize)]
pub struct Notification {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub user_id: Uuid,
    /// Short machine-readable kind, e.g. "pending_action", "offer_accepted", "onboarding".
    pub kind: String,
    pub title: String,
    pub body: String,
    /// Web path to open, e.g. "/pending-actions".
    pub link: Option<String>,
    pub read_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

/// Input for `hrms_store::notifications::notify`. Set `user_id` for an in-app row, `email_to` for an email,
/// or both. Never put sensitive data in a notification.
#[derive(Debug, Clone)]
pub struct NewNotification {
    pub organization_id: Uuid,
    pub user_id: Option<Uuid>,
    pub email_to: Option<String>,
    pub kind: String,
    pub title: String,
    pub body: String,
    pub link: Option<String>,
}
