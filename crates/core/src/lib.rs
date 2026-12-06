//! Domain types, validation and permission rules. No I/O lives here.
//!
//! Each domain area has its own module. Modules export:
//! - the entity struct (what the API returns),
//! - `New<Entity>` / `Update<Entity>` input structs,
//! - `validate()` functions that return `Error::Validation`.

pub mod auth;
pub mod error;
pub mod ids;
pub mod money;
pub mod serde_util;
pub mod validate;

// Domain modules (one per work package).
pub mod custom_fields;
pub mod departments; // WP-102
pub mod organization; // WP-000 reference slice: legal employers + work locations
pub mod personnel_actions; // WP-104
pub mod roles; // WP-101
pub mod workers; // WP-103 // WP-105

pub use error::{Error, FieldError, Result};

// v0.2 (see docs/engineering/v0.2-design.md)
pub mod accounts;
pub mod agreements;
pub mod documents;
pub mod forms;
pub mod imports;
pub mod notifications;
pub mod offers;
pub mod onboarding;
pub mod pending;
pub mod policies;
pub mod rules;
pub mod signatures;
pub mod templates;
