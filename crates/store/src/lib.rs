//! Persistence and application services.
//!
//! Every public operation in this crate follows the same shape (see `organization.rs`):
//! 1. `actor.require(Permission::…)?`
//! 2. validate the input with the `hrms_core` validator
//! 3. open a transaction, write, call `audit::record` in the same transaction, commit
//! 4. return the domain type from `hrms_core`
//!
//! Every query filters by `actor.organization_id`. Never trust an id from the
//! caller to belong to the caller's organization without that filter.

pub mod audit;
pub mod crypto;
pub mod db;
pub mod users;

pub mod custom_fields;
pub mod departments; // WP-102
pub mod organization; // WP-000 reference slice
pub mod personnel_actions; // WP-104
pub mod roles; // WP-101
pub mod workers; // WP-103 // WP-105

// v0.2 (see docs/engineering/v0.2-design.md)
pub mod accounts;
pub mod agreements;
pub mod documents;
pub mod imports;
pub mod notifications;
pub mod offers;
pub mod onboarding;
pub mod pending;
pub mod policies;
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
pub mod pay_inputs;
pub mod pay_periods;
pub mod pay_runs;
pub mod reports;
pub mod scheduling;
pub mod scopes;
pub mod shift_board;
pub mod terminology;
pub mod time_entries;
pub mod time_off;
pub mod time_off_requests;
pub mod timesheets;
pub mod training;
pub mod webhooks;
pub mod work_logs;
pub mod year_end;

#[cfg(test)]
pub mod testing;

pub use db::Store;
