//! One file per domain area. Each exposes `pub fn routes() -> Router<AppState>`
//! with paths relative to `/api/v1`. Register new modules in `all()`.
use axum::Router;

use crate::AppState;

pub mod audit;
pub mod auth;
pub mod custom_fields;
pub mod departments; // WP-102
pub mod organization; // WP-000 reference slice
pub mod personnel_actions; // WP-104
pub mod roles; // WP-101
pub mod system;
pub mod workers; // WP-103 // WP-105

// v0.2
pub mod accounts;
pub mod agreements;
pub mod documents;
pub mod imports;
pub mod notifications;
pub mod offers;
pub mod onboarding;
pub mod pending;
pub mod policies;
pub mod public;
pub mod rules;
pub mod signatures;
pub mod templates;

// v0.3–v0.5
pub mod cases;
pub mod compliance;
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

pub fn all() -> Router<AppState> {
    Router::new()
        .merge(system::routes())
        .merge(auth::routes())
        .merge(audit::routes())
        .merge(organization::routes())
        .merge(roles::routes())
        .merge(departments::routes())
        .merge(workers::routes())
        .merge(personnel_actions::routes())
        .merge(custom_fields::routes())
        .merge(accounts::routes())
        .merge(agreements::routes())
        .merge(documents::routes())
        .merge(imports::routes())
        .merge(notifications::routes())
        .merge(offers::routes())
        .merge(onboarding::routes())
        .merge(pending::routes())
        .merge(policies::routes())
        .merge(public::routes())
        .merge(rules::routes())
        .merge(signatures::routes())
        .merge(templates::routes())
        .merge(cases::routes())
        .merge(compliance::routes())
        .merge(contractor_payments::routes())
        .merge(corrective::routes())
        .merge(exports::routes())
        .merge(feedback::routes())
        .merge(offboarding::routes())
        .merge(pay_inputs::routes())
        .merge(pay_periods::routes())
        .merge(pay_runs::routes())
        .merge(reports::routes())
        .merge(scheduling::routes())
        .merge(scopes::routes())
        .merge(shift_board::routes())
        .merge(terminology::routes())
        .merge(time_entries::routes())
        .merge(time_off::routes())
        .merge(time_off_requests::routes())
        .merge(timesheets::routes())
        .merge(training::routes())
        .merge(webhooks::routes())
        .merge(work_logs::routes())
        .merge(year_end::routes())
}
