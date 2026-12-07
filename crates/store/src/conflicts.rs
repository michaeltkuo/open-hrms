//! Conflict and minor-worker checks (WP-304). Gathers the facts for one candidate assignment and runs the
//! pure rules in `hrms_core::conflicts::check`.
//!
//! Runs inside the caller's transaction (`assign_in_tx`), so it reads through the transaction's connection
//! only: the in-memory test store has one connection and must never be asked for a second one.
//!
//! Date of birth is sensitive. It is decrypted here with `crypto` and reduced to `age_years` before it
//! reaches core. No audit row is written for this read, and the value is never returned or logged.
use chrono::{DateTime, Duration, NaiveDate, Utc};
use hrms_core::conflicts::{self, Candidate, ConflictWarning, Severity};
use hrms_core::workers::{FlsaStatus, WorkerType};
use hrms_core::{Error, FieldError, Result};
use sqlx::SqliteConnection;
use uuid::Uuid;

use crate::crypto::Crypto;
use crate::db::db_err;
use crate::scheduling::load_shift;

/// How far either side of the shift to look for other assignments, in days.
const WINDOW_DAYS: i64 = 7;

#[derive(sqlx::FromRow)]
struct LocationRow {
    time_zone: String,
    address_state: String,
}

#[derive(sqlx::FromRow)]
struct WorkerRow {
    worker_type: String,
    flsa_status: Option<String>,
}

#[derive(sqlx::FromRow)]
struct OtherShiftRow {
    starts_at: DateTime<Utc>,
    ends_at: DateTime<Utc>,
}

#[derive(sqlx::FromRow)]
struct TimeOffRow {
    start_date: NaiveDate,
    end_date: NaiveDate,
}

fn corrupt(what: &str) -> Error {
    Error::Internal(format!("corrupt {what} in database"))
}

/// Checks a worker against a shift before they are assigned to it.
///
/// Returns the warnings (`Warn` findings) when nothing blocks. When any finding blocks, returns
/// `Error::Validation` on `worker_id` with one message per blocking finding.
pub async fn check_assignment(
    conn: &mut SqliteConnection,
    crypto: &Crypto,
    org: Uuid,
    shift_id: Uuid,
    worker_id: Uuid,
) -> Result<Vec<ConflictWarning>> {
    let shift = load_shift(conn, org, shift_id).await?;

    let location = sqlx::query_as::<_, LocationRow>(
        "SELECT time_zone, address_state FROM work_locations WHERE organization_id = ? AND id = ?",
    )
    .bind(org)
    .bind(shift.location_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)?
    .ok_or(Error::NotFound("work_location"))?;

    let worker = sqlx::query_as::<_, WorkerRow>(
        "SELECT worker_type, flsa_status FROM workers WHERE organization_id = ? AND id = ?",
    )
    .bind(org)
    .bind(worker_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)?
    .ok_or(Error::NotFound("worker"))?;
    let worker_type =
        WorkerType::parse(&worker.worker_type).ok_or_else(|| corrupt("worker type"))?;
    let flsa = worker
        .flsa_status
        .as_deref()
        .map(|s| FlsaStatus::parse(s).ok_or_else(|| corrupt("flsa status")))
        .transpose()?;

    let work_date = hrms_core::time::local_date(shift.starts_at, &location.time_zone);

    // Date of birth: decrypted, reduced to an age, never audited or returned.
    let dob_enc = sqlx::query_as::<_, (Option<Vec<u8>>,)>(
        "SELECT dob_enc FROM worker_sensitive WHERE organization_id = ? AND worker_id = ?",
    )
    .bind(org)
    .bind(worker_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)?
    .and_then(|(b,)| b);
    let age_years = dob_enc
        .map(|b| -> Result<u32> {
            let dob = NaiveDate::parse_from_str(&crypto.decrypt_str(&b)?, "%Y-%m-%d")
                .map_err(|_| corrupt("date of birth"))?;
            Ok(conflicts::age_on(dob, work_date))
        })
        .transpose()?;

    // Other assigned shifts of this worker near this one (cancelled shifts do not count).
    let window = Duration::days(WINDOW_DAYS);
    let other_shifts = sqlx::query_as::<_, OtherShiftRow>(
        "SELECT s.starts_at, s.ends_at
         FROM shift_assignments a
         JOIN shifts s ON s.organization_id = a.organization_id AND s.id = a.shift_id
         WHERE a.organization_id = ? AND a.worker_id = ? AND a.status = 'assigned'
           AND a.shift_id <> ? AND s.status <> 'cancelled'",
    )
    .bind(org)
    .bind(worker_id)
    .bind(shift_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?
    .into_iter()
    .filter(|r| r.starts_at >= shift.starts_at - window && r.starts_at <= shift.ends_at + window)
    .map(|r| (r.starts_at, r.ends_at))
    .collect();

    // Approved time off for this worker.
    let time_off = sqlx::query_as::<_, TimeOffRow>(
        "SELECT start_date, end_date FROM time_off_requests
         WHERE organization_id = ? AND worker_id = ? AND status = 'approved'",
    )
    .bind(org)
    .bind(worker_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?
    .into_iter()
    .map(|r| (r.start_date, r.end_date))
    .collect();

    let candidate = Candidate {
        shift: (shift.starts_at, shift.ends_at),
        tz: location.time_zone,
        worker_type,
        flsa,
        age_years,
        state: location.address_state,
        other_shifts,
        time_off,
    };
    let warnings = conflicts::check(&candidate);
    if conflicts::has_block(&warnings) {
        let errors = warnings
            .iter()
            .filter(|w| w.severity == Severity::Block)
            .map(|w| FieldError::new("worker_id", w.message.clone()))
            .collect();
        return Err(Error::Validation(errors));
    }
    Ok(warnings)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use hrms_core::auth::Actor;
    use hrms_core::conflicts::ConflictKind;
    use hrms_core::money::Cents;
    use hrms_core::organization::{Address, NewLegalEmployer, NewWorkLocation};
    use hrms_core::roles::{Eeo1Category, NewJobRole, PayBasis as RolePayBasis, WorkerEligibility};
    use hrms_core::scheduling::{AssignmentStatus, NewShift, Shift};
    use hrms_core::workers::{FlsaStatus, NewWorker, SensitivePatch, WorkerStatus, WorkerType};

    use crate::Store;
    use crate::organization;
    use crate::roles;
    use crate::scheduling::{assign, assign_with_warnings, create_shift};
    use crate::testing::setup;
    use crate::workers::{create_worker, set_sensitive};

    struct Fixture {
        store: Store,
        owner: Actor,
        location: Uuid,
        role: Uuid,
    }

    fn addr() -> Address {
        Address {
            line1: "1 Main St".into(),
            line2: None,
            city: "Orlando".into(),
            state: "FL".into(),
            postal_code: "32801".into(),
        }
    }

    async fn fixture() -> Fixture {
        let (store, owner) = setup().await;
        let employer = organization::create_legal_employer(
            &store,
            &owner,
            NewLegalEmployer {
                name: "Studio LLC".into(),
                ein: None,
                address: addr(),
            },
        )
        .await
        .unwrap();
        let location = organization::create_work_location(
            &store,
            &owner,
            NewWorkLocation {
                legal_employer_id: employer.id,
                name: "HQ".into(),
                address: addr(),
                time_zone: "America/New_York".into(),
            },
        )
        .await
        .unwrap();
        let role = roles::create_job_role(
            &store,
            &owner,
            NewJobRole {
                name: "Server".into(),
                description: None,
                default_pay_basis: RolePayBasis::PerShift,
                default_rate: Some(Cents(10000)),
                eligibility: WorkerEligibility::Both,
                workers_comp_code: None,
                eeo1_category: Some(Eeo1Category::ServiceWorkers),
                flsa_exempt_eligible: None,
            },
        )
        .await
        .unwrap();
        Fixture {
            store,
            owner,
            location: location.id,
            role: role.id,
        }
    }

    impl Fixture {
        /// An active non-exempt employee, optionally with a date of birth.
        async fn worker(&self, first: &str, dob: Option<NaiveDate>) -> Uuid {
            let employer = organization::list_legal_employers(&self.store, &self.owner)
                .await
                .unwrap()
                .remove(0);
            let w = create_worker(
                &self.store,
                &self.owner,
                NewWorker {
                    legal_first_name: first.into(),
                    legal_middle_name: None,
                    legal_last_name: "Lee".into(),
                    preferred_name: None,
                    email: None,
                    phone: None,
                    address: None,
                    custom_fields: Default::default(),
                    worker_type: WorkerType::Employee,
                    status: WorkerStatus::Candidate,
                    legal_employer_id: employer.id,
                    home_location_id: None,
                    department_id: None,
                    manager_id: None,
                    flsa_status: Some(FlsaStatus::NonExempt),
                    contractor_entity: None,
                    business_name: None,
                    start_date: None,
                    end_date: None,
                },
            )
            .await
            .unwrap();
            sqlx::query("UPDATE workers SET status = 'active' WHERE id = ?")
                .bind(w.id)
                .execute(&self.store.pool)
                .await
                .unwrap();
            if let Some(d) = dob {
                set_sensitive(
                    &self.store,
                    &self.owner,
                    w.id,
                    SensitivePatch {
                        date_of_birth: Some(Some(d)),
                        ..Default::default()
                    },
                )
                .await
                .unwrap();
            }
            w.id
        }

        /// A shift on a December 2026 day, starting at `start_utc` (UTC hour) for `hours` hours.
        async fn shift(&self, day: u32, start_utc: u32, hours: u32) -> Shift {
            create_shift(
                &self.store,
                &self.owner,
                NewShift {
                    event_id: None,
                    location_id: self.location,
                    role_id: self.role,
                    starts_at: Utc
                        .with_ymd_and_hms(2026, 12, day, start_utc, 0, 0)
                        .unwrap(),
                    ends_at: Utc
                        .with_ymd_and_hms(2026, 12, day, start_utc + hours, 0, 0)
                        .unwrap(),
                    unpaid_break_minutes: None,
                    headcount: Some(1),
                    fill_method: None,
                    pay_override: None,
                    notes: None,
                },
            )
            .await
            .unwrap()
        }
    }

    fn validation_fields<T: std::fmt::Debug>(r: Result<T>) -> Vec<String> {
        match r {
            Err(Error::Validation(errs)) => errs.into_iter().map(|e| e.field).collect(),
            other => panic!("expected validation error, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn double_booked_worker_is_refused() {
        let f = fixture().await;
        let w = f.worker("Ana", None).await;
        let first = f.shift(7, 13, 8).await;
        let overlap = f.shift(7, 18, 4).await;
        assign(&f.store, &f.owner, first.id, w).await.unwrap();
        assert_eq!(
            validation_fields(assign(&f.store, &f.owner, overlap.id, w).await),
            ["worker_id"]
        );
    }

    #[tokio::test]
    async fn overtime_projection_returns_a_warning_but_assigns() {
        let f = fixture().await;
        let w = f.worker("Bo", None).await;
        // Sunday to Wednesday, 10 hours each: 40 hours, no warning yet.
        for day in 6..=9 {
            let s = f.shift(day, 13, 10).await;
            let r = assign_with_warnings(&f.store, &f.owner, s.id, w)
                .await
                .unwrap();
            assert!(r.warnings.is_empty(), "day {day}: {:?}", r.warnings);
        }
        // Thursday pushes the week to 50 hours.
        let fifth = f.shift(10, 13, 10).await;
        let r = assign_with_warnings(&f.store, &f.owner, fifth.id, w)
            .await
            .unwrap();
        assert_eq!(r.assignment.status, AssignmentStatus::Assigned);
        assert_eq!(r.warnings.len(), 1);
        assert_eq!(r.warnings[0].kind, ConflictKind::ProjectedOvertime);
        assert_eq!(r.warnings[0].severity, Severity::Warn);
    }

    #[tokio::test]
    async fn fifteen_year_old_four_hour_school_day_is_refused() {
        let f = fixture().await;
        let dob = NaiveDate::from_ymd_opt(2011, 6, 15).unwrap();
        let w = f.worker("Cy", Some(dob)).await;
        // Tuesday 2026-12-08: 4 hours (13:00 to 17:00 UTC, 8 am to noon local) is over the 3 hour cap.
        let long = f.shift(8, 13, 4).await;
        assert_eq!(
            validation_fields(assign(&f.store, &f.owner, long.id, w).await),
            ["worker_id"]
        );
        // Two hours on the same school day is allowed, with a school-calendar reminder.
        let short = f.shift(8, 13, 2).await;
        let r = assign_with_warnings(&f.store, &f.owner, short.id, w)
            .await
            .unwrap();
        assert!(
            r.warnings
                .iter()
                .any(|x| x.kind == ConflictKind::MinorSchoolDay)
        );
    }

    #[tokio::test]
    async fn adult_without_date_of_birth_has_no_minor_checks() {
        let f = fixture().await;
        let w = f.worker("Di", None).await;
        let long = f.shift(8, 13, 9).await;
        let r = assign_with_warnings(&f.store, &f.owner, long.id, w)
            .await
            .unwrap();
        assert!(r.warnings.is_empty());
    }

    #[tokio::test]
    async fn other_organization_cannot_check_a_shift() {
        let f = fixture().await;
        let w = f.worker("Ed", None).await;
        let s = f.shift(8, 13, 4).await;
        let mut tx = f.store.begin().await.unwrap();
        assert!(
            check_assignment(&mut tx, &f.store.crypto, Uuid::nil(), s.id, w)
                .await
                .is_err()
        );
        tx.rollback().await.unwrap();
    }
}
