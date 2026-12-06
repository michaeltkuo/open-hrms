//! Pay schedules and pay periods (WP-301, PRL-1).
//!
//! Reads need `PayRead`, or self-service: a worker may read the schedules and periods of their own
//! legal employer (for timesheets). Writes need `PayManage`. Periods are generated on demand by
//! `ensure_periods` / `period_for`; each new period emits `pay_period.created`.
use chrono::{DateTime, Duration, NaiveDate, Utc};
use hrms_core::auth::{Actor, Permission};
use hrms_core::ids::new_id;
use hrms_core::pay_periods::*;
use hrms_core::{Error, FieldError, Result};
use uuid::Uuid;

use crate::Store;
use crate::audit;
use crate::db::{Tx, db_err, now};
use crate::webhooks;

const SCHEDULE: &str = "pay_schedule";
const PERIOD: &str = "pay_period";

/// Periods are generated from this many days before today, so the current period always exists.
const LOOKBACK_DAYS: i64 = 31;

#[derive(sqlx::FromRow)]
struct ScheduleRow {
    id: Uuid,
    organization_id: Uuid,
    legal_employer_id: Uuid,
    name: String,
    frequency: String,
    anchor_start: NaiveDate,
    pay_day_offset_days: i32,
    active: bool,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl TryFrom<ScheduleRow> for PaySchedule {
    type Error = Error;
    fn try_from(r: ScheduleRow) -> Result<Self> {
        Ok(PaySchedule {
            id: r.id,
            organization_id: r.organization_id,
            legal_employer_id: r.legal_employer_id,
            name: r.name,
            frequency: Frequency::parse(&r.frequency)
                .ok_or_else(|| Error::internal(format!("unknown frequency {}", r.frequency)))?,
            anchor_start: r.anchor_start,
            pay_day_offset_days: r.pay_day_offset_days,
            active: r.active,
            created_at: r.created_at,
            updated_at: r.updated_at,
        })
    }
}

#[derive(sqlx::FromRow)]
struct PeriodRow {
    id: Uuid,
    organization_id: Uuid,
    schedule_id: Uuid,
    start_date: NaiveDate,
    end_date: NaiveDate,
    pay_date: NaiveDate,
    status: String,
    created_at: DateTime<Utc>,
}

impl TryFrom<PeriodRow> for PayPeriod {
    type Error = Error;
    fn try_from(r: PeriodRow) -> Result<Self> {
        Ok(PayPeriod {
            id: r.id,
            organization_id: r.organization_id,
            schedule_id: r.schedule_id,
            start_date: r.start_date,
            end_date: r.end_date,
            pay_date: r.pay_date,
            status: PeriodStatus::parse(&r.status)
                .ok_or_else(|| Error::internal(format!("unknown period status {}", r.status)))?,
            created_at: r.created_at,
        })
    }
}

const SCHEDULE_COLS: &str = "id, organization_id, legal_employer_id, name, frequency, anchor_start, pay_day_offset_days, active, created_at, updated_at";
const PERIOD_COLS: &str =
    "id, organization_id, schedule_id, start_date, end_date, pay_date, status, created_at";

fn invalid(field: &str, message: &str) -> Error {
    Error::Validation(vec![FieldError::new(field, message)])
}

/// Cross-entity check: the legal employer exists in this organization and is active.
async fn check_employer(tx: &mut Tx, organization_id: Uuid, employer_id: Uuid) -> Result<()> {
    let active: Option<bool> = sqlx::query_scalar(
        "SELECT active FROM legal_employers WHERE organization_id = ? AND id = ?",
    )
    .bind(organization_id)
    .bind(employer_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db_err)?;
    match active {
        None => Err(invalid("legal_employer_id", "does not exist")),
        Some(false) => Err(invalid("legal_employer_id", "is inactive")),
        Some(true) => Ok(()),
    }
}

/// The legal employer of the worker linked to `actor`, if any.
async fn own_employer(store: &Store, actor: &Actor) -> Result<Option<Uuid>> {
    let Some(worker_id) = actor.worker_id else {
        return Ok(None);
    };
    sqlx::query_scalar("SELECT legal_employer_id FROM workers WHERE organization_id = ? AND id = ?")
        .bind(actor.organization_id)
        .bind(worker_id)
        .fetch_optional(&store.pool)
        .await
        .map_err(db_err)
}

/// Read access to one legal employer's pay setup: `PayRead`, or self-service for its workers.
async fn require_pay_read(store: &Store, actor: &Actor, employer_id: Uuid) -> Result<()> {
    if actor.has(Permission::PayRead) {
        return Ok(());
    }
    if own_employer(store, actor).await? == Some(employer_id) {
        return Ok(());
    }
    actor.require(Permission::PayRead)
}

async fn load_schedule(store: &Store, organization_id: Uuid, id: Uuid) -> Result<PaySchedule> {
    sqlx::query_as::<_, ScheduleRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {SCHEDULE_COLS} FROM pay_schedules WHERE organization_id = ? AND id = ?"
    )))
    .bind(organization_id)
    .bind(id)
    .fetch_optional(&store.pool)
    .await
    .map_err(db_err)?
    .ok_or(Error::NotFound(SCHEDULE))?
    .try_into()
}

async fn load_period(store: &Store, organization_id: Uuid, id: Uuid) -> Result<PayPeriod> {
    sqlx::query_as::<_, PeriodRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {PERIOD_COLS} FROM pay_periods WHERE organization_id = ? AND id = ?"
    )))
    .bind(organization_id)
    .bind(id)
    .fetch_optional(&store.pool)
    .await
    .map_err(db_err)?
    .ok_or(Error::NotFound(PERIOD))?
    .try_into()
}

// ---------- schedules ----------

pub async fn create_pay_schedule(
    store: &Store,
    actor: &Actor,
    input: NewPaySchedule,
) -> Result<PaySchedule> {
    actor.require(Permission::PayManage)?;
    validate_new_pay_schedule(&input)?;
    let t = now();
    let s = PaySchedule {
        id: new_id(),
        organization_id: actor.organization_id,
        legal_employer_id: input.legal_employer_id,
        name: input.name.trim().to_string(),
        frequency: input.frequency,
        anchor_start: input.anchor_start,
        pay_day_offset_days: input.pay_day_offset_days,
        active: true,
        created_at: t,
        updated_at: t,
    };
    let mut tx = store.begin().await?;
    check_employer(&mut tx, actor.organization_id, s.legal_employer_id).await?;
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "INSERT INTO pay_schedules ({SCHEDULE_COLS}) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"
    )))
    .bind(s.id)
    .bind(s.organization_id)
    .bind(s.legal_employer_id)
    .bind(&s.name)
    .bind(s.frequency.as_str())
    .bind(s.anchor_start)
    .bind(s.pay_day_offset_days)
    .bind(s.active)
    .bind(s.created_at)
    .bind(s.updated_at)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    audit::record(
        &mut tx,
        actor,
        "create",
        SCHEDULE,
        s.id,
        None::<&()>,
        Some(&s),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(s)
}

pub async fn get_pay_schedule(store: &Store, actor: &Actor, id: Uuid) -> Result<PaySchedule> {
    let s = load_schedule(store, actor.organization_id, id).await?;
    require_pay_read(store, actor, s.legal_employer_id).await?;
    Ok(s)
}

/// All schedules with `PayRead`; otherwise only those of the actor's own legal employer.
pub async fn list_pay_schedules(store: &Store, actor: &Actor) -> Result<Vec<PaySchedule>> {
    let rows = if actor.has(Permission::PayRead) {
        sqlx::query_as::<_, ScheduleRow>(sqlx::AssertSqlSafe(format!(
            "SELECT {SCHEDULE_COLS} FROM pay_schedules WHERE organization_id = ? ORDER BY name"
        )))
        .bind(actor.organization_id)
        .fetch_all(&store.pool)
        .await
        .map_err(db_err)?
    } else {
        let Some(employer) = own_employer(store, actor).await? else {
            return actor.require(Permission::PayRead).map(|_| vec![]);
        };
        sqlx::query_as::<_, ScheduleRow>(sqlx::AssertSqlSafe(format!(
            "SELECT {SCHEDULE_COLS} FROM pay_schedules WHERE organization_id = ? AND legal_employer_id = ? ORDER BY name"
        )))
        .bind(actor.organization_id)
        .bind(employer)
        .fetch_all(&store.pool)
        .await
        .map_err(db_err)?
    };
    rows.into_iter().map(PaySchedule::try_from).collect()
}

pub async fn update_pay_schedule(
    store: &Store,
    actor: &Actor,
    id: Uuid,
    input: UpdatePaySchedule,
) -> Result<PaySchedule> {
    actor.require(Permission::PayManage)?;
    validate_update_pay_schedule(&input)?;
    let before = load_schedule(store, actor.organization_id, id).await?;
    let mut after = before.clone();
    if let Some(name) = input.name {
        after.name = name.trim().to_string();
    }
    if let Some(offset) = input.pay_day_offset_days {
        after.pay_day_offset_days = offset;
    }
    if let Some(active) = input.active {
        after.active = active;
    }
    after.updated_at = now();
    let mut tx = store.begin().await?;
    // Same rule as work locations: nothing changes under an inactive legal employer.
    check_employer(&mut tx, actor.organization_id, after.legal_employer_id).await?;
    sqlx::query(
        "UPDATE pay_schedules SET name = ?, pay_day_offset_days = ?, active = ?, updated_at = ?
         WHERE organization_id = ? AND id = ?",
    )
    .bind(&after.name)
    .bind(after.pay_day_offset_days)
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
        SCHEDULE,
        id,
        Some(&before),
        Some(&after),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(after)
}

// ---------- periods ----------

/// Inserts the period starting `start` if it does not exist yet. Returns the new period, or `None`
/// when it was already there (idempotent).
async fn insert_period_if_missing(
    tx: &mut Tx,
    actor: &Actor,
    schedule: &PaySchedule,
    start: NaiveDate,
    end: NaiveDate,
) -> Result<Option<PayPeriod>> {
    let p = PayPeriod {
        id: new_id(),
        organization_id: actor.organization_id,
        schedule_id: schedule.id,
        start_date: start,
        end_date: end,
        pay_date: pay_date(end, schedule.pay_day_offset_days),
        status: PeriodStatus::Open,
        created_at: now(),
    };
    let inserted = sqlx::query(
        "INSERT INTO pay_periods (id, organization_id, schedule_id, start_date, end_date, pay_date, status, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT (schedule_id, start_date) DO NOTHING",
    )
    .bind(p.id)
    .bind(p.organization_id)
    .bind(p.schedule_id)
    .bind(p.start_date)
    .bind(p.end_date)
    .bind(p.pay_date)
    .bind(p.status.as_str())
    .bind(p.created_at)
    .execute(&mut **tx)
    .await
    .map_err(db_err)?
    .rows_affected();
    if inserted == 0 {
        return Ok(None);
    }
    audit::record(tx, actor, "create", PERIOD, p.id, None::<&()>, Some(&p)).await?;
    webhooks::emit(
        tx,
        actor.organization_id,
        "pay_period.created",
        serde_json::json!({
            "id": p.id,
            "schedule_id": p.schedule_id,
            "start_date": p.start_date,
            "end_date": p.end_date,
            "pay_date": p.pay_date,
        }),
    )
    .await?;
    Ok(Some(p))
}

/// Creates the missing periods from the period containing today minus 31 days through `through`,
/// and returns every period of the schedule in that range. Safe to call repeatedly.
pub async fn ensure_periods(
    store: &Store,
    actor: &Actor,
    schedule_id: Uuid,
    through: NaiveDate,
) -> Result<Vec<PayPeriod>> {
    actor.require(Permission::PayManage)?;
    let today = Utc::now().date_naive();
    validate_through(through, today)?;
    let schedule = load_schedule(store, actor.organization_id, schedule_id).await?;
    let first = period_containing(
        schedule.frequency,
        schedule.anchor_start,
        today - Duration::days(LOOKBACK_DAYS),
    )
    .0;

    let mut tx = store.begin().await?;
    let next = |from: NaiveDate| periods_from(schedule.frequency, schedule.anchor_start, from, 1);
    let mut current = next(first);
    while let Some(&(start, end)) = current.first() {
        if start > through {
            break;
        }
        insert_period_if_missing(&mut tx, actor, &schedule, start, end).await?;
        current = next(end + Duration::days(1));
    }
    tx.commit().await.map_err(db_err)?;
    list_periods_in_range(store, actor.organization_id, schedule_id, first, through).await
}

async fn list_periods_in_range(
    store: &Store,
    organization_id: Uuid,
    schedule_id: Uuid,
    from: NaiveDate,
    to: NaiveDate,
) -> Result<Vec<PayPeriod>> {
    let rows = sqlx::query_as::<_, PeriodRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {PERIOD_COLS} FROM pay_periods
         WHERE organization_id = ? AND schedule_id = ? AND start_date <= ? AND end_date >= ?
         ORDER BY start_date"
    )))
    .bind(organization_id)
    .bind(schedule_id)
    .bind(to)
    .bind(from)
    .fetch_all(&store.pool)
    .await
    .map_err(db_err)?;
    rows.into_iter().map(PayPeriod::try_from).collect()
}

/// Periods of a schedule that overlap `from..=to`, in start-date order.
pub async fn list_periods(
    store: &Store,
    actor: &Actor,
    schedule_id: Uuid,
    from: NaiveDate,
    to: NaiveDate,
) -> Result<Vec<PayPeriod>> {
    validate_period_range(from, to)?;
    let schedule = load_schedule(store, actor.organization_id, schedule_id).await?;
    require_pay_read(store, actor, schedule.legal_employer_id).await?;
    list_periods_in_range(store, actor.organization_id, schedule_id, from, to).await
}

/// The period containing `date`, creating it if it is missing.
pub async fn period_for(
    store: &Store,
    actor: &Actor,
    schedule_id: Uuid,
    date: NaiveDate,
) -> Result<PayPeriod> {
    actor.require(Permission::PayManage)?;
    validate_through(date, Utc::now().date_naive())?;
    let schedule = load_schedule(store, actor.organization_id, schedule_id).await?;
    let (start, end) = period_containing(schedule.frequency, schedule.anchor_start, date);
    let mut tx = store.begin().await?;
    insert_period_if_missing(&mut tx, actor, &schedule, start, end).await?;
    tx.commit().await.map_err(db_err)?;
    let row = sqlx::query_as::<_, PeriodRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {PERIOD_COLS} FROM pay_periods WHERE organization_id = ? AND schedule_id = ? AND start_date = ?"
    )))
    .bind(actor.organization_id)
    .bind(schedule_id)
    .bind(start)
    .fetch_one(&store.pool)
    .await
    .map_err(db_err)?;
    row.try_into()
}

pub async fn get_pay_period(store: &Store, actor: &Actor, id: Uuid) -> Result<PayPeriod> {
    let p = load_period(store, actor.organization_id, id).await?;
    let schedule = load_schedule(store, actor.organization_id, p.schedule_id).await?;
    require_pay_read(store, actor, schedule.legal_employer_id).await?;
    Ok(p)
}

/// Sets a period's status inside the caller's transaction (used by pay runs, WP-404). The caller
/// has already checked the actor's permissions and the period's organization.
pub async fn set_period_status(tx: &mut Tx, period_id: Uuid, status: PeriodStatus) -> Result<()> {
    let changed = sqlx::query("UPDATE pay_periods SET status = ? WHERE id = ?")
        .bind(status.as_str())
        .bind(period_id)
        .execute(&mut **tx)
        .await
        .map_err(db_err)?
        .rows_affected();
    if changed == 0 {
        return Err(Error::NotFound(PERIOD));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audit::{AuditQuery, list as audit_list};
    use crate::organization::{create_legal_employer, update_legal_employer};
    use crate::testing::{actor_with, setup};
    use crate::users::{NewUser, authenticate, create_token, create_user};
    use crate::workers::create_worker;
    use chrono::Datelike;
    use hrms_core::auth::{AccessRole, ActorType};
    use hrms_core::organization::{Address, NewLegalEmployer, UpdateLegalEmployer};
    use hrms_core::workers::{FlsaStatus, NewWorker, WorkerStatus, WorkerType};

    fn address() -> Address {
        Address {
            line1: "1 Main St".into(),
            line2: None,
            city: "Orlando".into(),
            state: "FL".into(),
            postal_code: "32801".into(),
        }
    }

    async fn employer(store: &Store, owner: &Actor, name: &str) -> Uuid {
        create_legal_employer(
            store,
            owner,
            NewLegalEmployer {
                name: name.into(),
                ein: None,
                address: address(),
            },
        )
        .await
        .unwrap()
        .id
    }

    fn weekly(employer_id: Uuid, offset: i32) -> NewPaySchedule {
        NewPaySchedule {
            legal_employer_id: employer_id,
            name: "Weekly crew".into(),
            frequency: Frequency::Weekly,
            anchor_start: NaiveDate::from_ymd_opt(2026, 1, 4).unwrap(),
            pay_day_offset_days: offset,
        }
    }

    fn today() -> NaiveDate {
        Utc::now().date_naive()
    }

    async fn event_count(store: &Store, event: &str) -> i64 {
        sqlx::query_scalar("SELECT COUNT(*) FROM webhook_events WHERE event = ?")
            .bind(event)
            .fetch_one(&store.pool)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn schedule_crud_with_audit() {
        let (store, owner) = setup().await;
        let e = employer(&store, &owner, "Studio LLC").await;
        let s = create_pay_schedule(&store, &owner, weekly(e, 5))
            .await
            .unwrap();
        assert!(s.active);
        assert_eq!(get_pay_schedule(&store, &owner, s.id).await.unwrap(), s);
        assert_eq!(
            list_pay_schedules(&store, &owner).await.unwrap(),
            vec![s.clone()]
        );

        let u = update_pay_schedule(
            &store,
            &owner,
            s.id,
            UpdatePaySchedule {
                name: Some("Crew".into()),
                pay_day_offset_days: Some(7),
                active: None,
            },
        )
        .await
        .unwrap();
        assert_eq!(u.name, "Crew");
        assert_eq!(u.pay_day_offset_days, 7);
        assert_eq!(u.frequency, Frequency::Weekly);

        let log = audit_list(
            &store,
            &owner,
            &AuditQuery {
                entity_id: Some(s.id),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(
            log.iter().map(|l| l.action.as_str()).collect::<Vec<_>>(),
            ["update", "create"]
        );
    }

    #[tokio::test]
    async fn schedule_requires_existing_active_employer() {
        let (store, owner) = setup().await;
        let missing = create_pay_schedule(&store, &owner, weekly(new_id(), 5)).await;
        let Err(Error::Validation(errs)) = missing else {
            panic!("missing employer must be rejected")
        };
        assert_eq!(errs[0].field, "legal_employer_id");

        let e = employer(&store, &owner, "Studio LLC").await;
        let s = create_pay_schedule(&store, &owner, weekly(e, 5))
            .await
            .unwrap();
        update_legal_employer(
            &store,
            &owner,
            e,
            UpdateLegalEmployer {
                active: Some(false),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let Err(Error::Validation(errs)) = create_pay_schedule(&store, &owner, weekly(e, 5)).await
        else {
            panic!("inactive employer must be rejected")
        };
        assert_eq!(errs[0].message, "is inactive");
        assert!(matches!(
            update_pay_schedule(
                &store,
                &owner,
                s.id,
                UpdatePaySchedule {
                    name: Some("Renamed".into()),
                    ..Default::default()
                },
            )
            .await,
            Err(Error::Validation(_))
        ));
    }

    #[tokio::test]
    async fn ensure_periods_is_idempotent_and_sets_pay_date() {
        let (store, owner) = setup().await;
        let e = employer(&store, &owner, "Studio LLC").await;
        let s = create_pay_schedule(&store, &owner, weekly(e, 5))
            .await
            .unwrap();
        let through = today() + Duration::days(60);

        let first = ensure_periods(&store, &owner, s.id, through).await.unwrap();
        assert!(!first.is_empty());
        for p in &first {
            assert_eq!(p.pay_date, p.end_date + Duration::days(5), "{p:?}");
            assert_eq!((p.end_date - p.start_date).num_days(), 6);
            assert_eq!(p.status, PeriodStatus::Open);
        }
        // The period containing today is among them.
        assert!(
            first
                .iter()
                .any(|p| p.start_date <= today() && today() <= p.end_date)
        );
        let created = event_count(&store, "pay_period.created").await;
        assert_eq!(created as usize, first.len());

        let second = ensure_periods(&store, &owner, s.id, through).await.unwrap();
        assert_eq!(second, first);
        assert_eq!(event_count(&store, "pay_period.created").await, created);
    }

    #[tokio::test]
    async fn period_for_creates_missing_period_once() {
        let (store, owner) = setup().await;
        let e = employer(&store, &owner, "Studio LLC").await;
        let s = create_pay_schedule(
            &store,
            &owner,
            NewPaySchedule {
                frequency: Frequency::Monthly,
                ..weekly(e, 3)
            },
        )
        .await
        .unwrap();
        let date = today() + Duration::days(400);
        let p = period_for(&store, &owner, s.id, date).await.unwrap();
        assert!(p.start_date <= date && date <= p.end_date);
        assert_eq!(p.start_date.day(), 1);
        assert_eq!(p.pay_date, p.end_date + Duration::days(3));
        assert_eq!(period_for(&store, &owner, s.id, date).await.unwrap(), p);
        assert_eq!(event_count(&store, "pay_period.created").await, 1);
    }

    #[tokio::test]
    async fn list_periods_returns_overlapping_range() {
        let (store, owner) = setup().await;
        let e = employer(&store, &owner, "Studio LLC").await;
        let s = create_pay_schedule(&store, &owner, weekly(e, 0))
            .await
            .unwrap();
        let from = NaiveDate::from_ymd_opt(2026, 1, 10).unwrap();
        let to = NaiveDate::from_ymd_opt(2026, 1, 20).unwrap();
        for day in [from, NaiveDate::from_ymd_opt(2026, 1, 11).unwrap(), to] {
            period_for(&store, &owner, s.id, day).await.unwrap();
        }
        let list = list_periods(&store, &owner, s.id, from, to).await.unwrap();
        // Jan 10 is in Jan 4–10; Jan 11–17 and Jan 18–24 overlap the window too.
        assert_eq!(
            list.iter().map(|p| p.start_date).collect::<Vec<_>>(),
            [
                NaiveDate::from_ymd_opt(2026, 1, 4).unwrap(),
                NaiveDate::from_ymd_opt(2026, 1, 11).unwrap(),
                NaiveDate::from_ymd_opt(2026, 1, 18).unwrap(),
            ]
        );
        assert!(matches!(
            list_periods(&store, &owner, s.id, to, from).await,
            Err(Error::Validation(_))
        ));
    }

    #[tokio::test]
    async fn set_period_status_locks_a_period() {
        let (store, owner) = setup().await;
        let e = employer(&store, &owner, "Studio LLC").await;
        let s = create_pay_schedule(&store, &owner, weekly(e, 5))
            .await
            .unwrap();
        let p = period_for(&store, &owner, s.id, today()).await.unwrap();
        let mut tx = store.begin().await.unwrap();
        set_period_status(&mut tx, p.id, PeriodStatus::Closed)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        assert_eq!(
            get_pay_period(&store, &owner, p.id).await.unwrap().status,
            PeriodStatus::Closed
        );

        let mut tx = store.begin().await.unwrap();
        assert!(matches!(
            set_period_status(&mut tx, new_id(), PeriodStatus::Closed).await,
            Err(Error::NotFound(_))
        ));
    }

    #[tokio::test]
    async fn permissions_enforced() {
        let (store, owner) = setup().await;
        let e = employer(&store, &owner, "Studio LLC").await;
        let s = create_pay_schedule(&store, &owner, weekly(e, 5))
            .await
            .unwrap();

        let manager = actor_with(&store, &owner, &[AccessRole::Manager]).await;
        assert!(matches!(
            get_pay_schedule(&store, &manager, s.id).await,
            Err(Error::Forbidden(_))
        ));
        assert!(matches!(
            create_pay_schedule(&store, &manager, weekly(e, 5)).await,
            Err(Error::Forbidden(_))
        ));

        // Accountants read pay setup but do not manage it.
        let accountant = actor_with(&store, &owner, &[AccessRole::Accountant]).await;
        assert!(get_pay_schedule(&store, &accountant, s.id).await.is_ok());
        assert!(matches!(
            ensure_periods(&store, &accountant, s.id, today()).await,
            Err(Error::Forbidden(_))
        ));

        let payroll = actor_with(&store, &owner, &[AccessRole::PayrollAdmin]).await;
        assert!(
            create_pay_schedule(&store, &payroll, weekly(e, 5))
                .await
                .is_ok()
        );
    }

    #[tokio::test]
    async fn other_organizations_are_invisible() {
        let (store, owner) = setup().await;
        let e = employer(&store, &owner, "Studio LLC").await;
        let s = create_pay_schedule(&store, &owner, weekly(e, 5))
            .await
            .unwrap();
        let p = period_for(&store, &owner, s.id, today()).await.unwrap();
        let other = Actor {
            organization_id: new_id(),
            ..owner.clone()
        };
        assert!(matches!(
            get_pay_schedule(&store, &other, s.id).await,
            Err(Error::NotFound(_))
        ));
        assert!(matches!(
            get_pay_period(&store, &other, p.id).await,
            Err(Error::NotFound(_))
        ));
        assert!(list_pay_schedules(&store, &other).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn worker_reads_own_employer_only() {
        let (store, owner) = setup().await;
        let mine = employer(&store, &owner, "Studio LLC").await;
        let theirs = employer(&store, &owner, "Other LLC").await;
        let s_mine = create_pay_schedule(&store, &owner, weekly(mine, 5))
            .await
            .unwrap();
        let s_theirs = create_pay_schedule(&store, &owner, weekly(theirs, 5))
            .await
            .unwrap();

        let worker = create_worker(
            &store,
            &owner,
            NewWorker {
                legal_first_name: "Ada".into(),
                legal_middle_name: None,
                legal_last_name: "Lovelace".into(),
                preferred_name: None,
                email: None,
                phone: None,
                address: None,
                custom_fields: Default::default(),
                worker_type: WorkerType::Employee,
                status: WorkerStatus::Candidate,
                legal_employer_id: mine,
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
        let u = create_user(
            &store,
            &owner,
            NewUser {
                email: format!("{}@test.dev", new_id()),
                display_name: "Ada".into(),
                password: None,
                roles: vec![AccessRole::Employee],
                worker_id: Some(worker.id),
            },
        )
        .await
        .unwrap();
        let t = create_token(&store, &owner, u.id, "test", ActorType::User)
            .await
            .unwrap();
        let ada = authenticate(&store, &t).await.unwrap();

        assert!(get_pay_schedule(&store, &ada, s_mine.id).await.is_ok());
        assert_eq!(
            list_pay_schedules(&store, &ada).await.unwrap(),
            vec![s_mine.clone()]
        );
        assert!(matches!(
            get_pay_schedule(&store, &ada, s_theirs.id).await,
            Err(Error::Forbidden(_))
        ));
        assert!(matches!(
            ensure_periods(&store, &ada, s_mine.id, today()).await,
            Err(Error::Forbidden(_))
        ));
    }
}
