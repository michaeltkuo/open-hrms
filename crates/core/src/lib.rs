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

// v0.3–v0.5 (see docs/engineering/v0.3-v0.5-design.md)
pub mod cases;
pub mod compliance;
pub mod conflicts;
pub mod contractor_payments;
pub mod corrective;
pub mod exports;
pub mod feedback;
pub mod offboarding;
pub mod overtime;
pub mod pay_calc;
pub mod pay_inputs;
pub mod pay_periods;
pub mod pay_runs;
pub mod reports;
pub mod scheduling;
pub mod scopes;
pub mod shift_board;
pub mod terminology;
pub mod time;
pub mod time_entries;
pub mod time_off;
pub mod time_off_requests;
pub mod timesheets;
pub mod training;
pub mod webhooks;
pub mod work_logs;
pub mod year_end;
