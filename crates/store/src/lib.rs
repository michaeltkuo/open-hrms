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

#[cfg(test)]
pub mod testing;

pub use db::Store;
