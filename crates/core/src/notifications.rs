//! Notifications (v0.2 scaffold; WP-202 adds list/read types). See `docs/engineering/v0.2-design.md`.
use chrono::{DateTime, Utc};
use serde::Serialize;
use uuid::Uuid;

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
