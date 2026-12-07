//! WP-509: scoped permissions for managers (PLT-2), end to end through the public services.
use std::collections::HashSet;

use chrono::NaiveDate;
use hrms_core::Error;
use hrms_core::auth::{AccessRole, Actor, ActorType};
use hrms_core::departments::NewDepartment;
use hrms_core::ids::new_id;
use hrms_core::organization::{Address, NewLegalEmployer, NewWorkLocation};
use hrms_core::pay_periods::{Frequency, NewPaySchedule};
use hrms_core::personnel_actions::{ActionType, NewPersonnelAction};
use hrms_core::scopes::{NewUserScope, ScopeKind};
use hrms_core::time_off::{AdjustBalance, NewTimeOffType};
use hrms_core::time_off_requests::{ApproveTimeOffRequest, DayPart, NewTimeOffRequest};
use hrms_core::workers::{
    EmploymentChange, FlsaStatus, NewWorker, WorkerFilter, WorkerStatus, WorkerType,
};
use hrms_store::Store;
use hrms_store::db::Page;
use hrms_store::users::{NewUser, authenticate, create_token, create_user, init_organization};
use uuid::Uuid;

fn addr() -> Address {
    Address {
        line1: "1 Main St".into(),
        line2: None,
        city: "Orlando".into(),
        state: "FL".into(),
        postal_code: "32801".into(),
    }
}

fn day(s: &str) -> NaiveDate {
    NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
}

/// A fresh organization with one legal employer and one work location, and its owner.
struct Org {
    store: Store,
    owner: Actor,
    employer: Uuid,
    location: Uuid,
    vacation: Uuid,
}

async fn org() -> Org {
    let store = Store::memory().await.unwrap();
    let b = init_organization(
        &store,
        "Scope Test Org",
        NewUser {
            email: format!("owner-{}@test.dev", new_id()),
            display_name: "Owner".into(),
            password: None,
            roles: vec![],
            worker_id: None,
        },
    )
    .await
    .unwrap();
    let owner = authenticate(&store, &b.token).await.unwrap();
    let employer = hrms_store::organization::create_legal_employer(
        &store,
        &owner,
        NewLegalEmployer {
            name: "Studio LLC".into(),
            ein: None,
            address: addr(),
        },
    )
    .await
    .unwrap()
    .id;
    let location = hrms_store::organization::create_work_location(
        &store,
        &owner,
        NewWorkLocation {
            legal_employer_id: employer,
            name: "HQ".into(),
            address: addr(),
            time_zone: "America/New_York".into(),
        },
    )
    .await
    .unwrap()
    .id;
    let vacation = hrms_store::time_off::create_time_off_type(
        &store,
        &owner,
        NewTimeOffType {
            name: "Vacation".into(),
            code: "VAC".into(),
            paid: true,
            tracks_balance: true,
        },
    )
    .await
    .unwrap()
    .id;
    Org {
        store,
        owner,
        employer,
        location,
        vacation,
    }
}

/// A worker at the org's employer and location, optionally reporting to `manager`.
async fn worker(o: &Org, first: &str, manager: Option<Uuid>, department: Option<Uuid>) -> Uuid {
    worker_at(o, o.employer, Some(o.location), first, manager, department).await
}

async fn worker_at(
    o: &Org,
    employer: Uuid,
    location: Option<Uuid>,
    first: &str,
    manager: Option<Uuid>,
    department: Option<Uuid>,
) -> Uuid {
    hrms_store::workers::create_worker(
        &o.store,
        &o.owner,
        NewWorker {
            legal_first_name: first.into(),
            legal_middle_name: None,
            legal_last_name: "Lovelace".into(),
            preferred_name: None,
            email: Some(format!("{}@test.dev", new_id())),
            phone: None,
            address: None,
            custom_fields: Default::default(),
            worker_type: WorkerType::Employee,
            status: WorkerStatus::Candidate,
            legal_employer_id: employer,
            home_location_id: location,
            department_id: department,
            manager_id: manager,
            flsa_status: Some(FlsaStatus::NonExempt),
            contractor_entity: None,
            business_name: None,
            start_date: None,
            end_date: None,
        },
    )
    .await
    .unwrap()
    .id
}

/// A signed-in person with `roles`, linked to `worker` when given.
async fn person(o: &Org, worker: Option<Uuid>, roles: &[AccessRole]) -> Actor {
    let u = create_user(
        &o.store,
        &o.owner,
        NewUser {
            email: format!("{}@test.dev", new_id()),
            display_name: "Person".into(),
            password: None,
            roles: roles.to_vec(),
            worker_id: worker,
        },
    )
    .await
    .unwrap();
    let t = create_token(&o.store, &o.owner, u.id, "test", ActorType::User)
        .await
        .unwrap();
    authenticate(&o.store, &t).await.unwrap()
}

async fn grant_scope(o: &Org, actor: &Actor, kind: ScopeKind, ref_id: Uuid) {
    hrms_store::scopes::add_user_scope(
        &o.store,
        &o.owner,
        actor.user_id,
        NewUserScope { kind, ref_id },
    )
    .await
    .unwrap();
}

async fn scope_of(store: &Store, actor: &Actor) -> Option<HashSet<Uuid>> {
    let mut conn = store.pool.acquire().await.unwrap();
    hrms_store::scopes::worker_scope(&mut conn, actor)
        .await
        .unwrap()
}

fn all_page() -> Page {
    Page {
        limit: 500,
        offset: 0,
    }
}

async fn listed_ids(store: &Store, actor: &Actor) -> HashSet<Uuid> {
    let (rows, _) =
        hrms_store::workers::list_workers(store, actor, &WorkerFilter::default(), all_page())
            .await
            .unwrap();
    rows.into_iter().map(|w| w.id).collect()
}

fn is_forbidden(r: &Result<impl std::fmt::Debug, Error>) -> bool {
    matches!(r, Err(Error::Forbidden(_)))
}

#[tokio::test]
async fn manager_sees_reports_direct_and_indirect_only() {
    let o = org().await;
    let lead = worker(&o, "Lead", None, None).await;
    let report = worker(&o, "Report", Some(lead), None).await;
    let deep = worker(&o, "Deep", Some(report), None).await;
    let outsider = worker(&o, "Outsider", None, None).await;
    let m = person(&o, Some(lead), &[AccessRole::Manager]).await;

    assert_eq!(
        scope_of(&o.store, &m).await,
        Some(HashSet::from([report, deep]))
    );

    let seen = listed_ids(&o.store, &m).await;
    assert!(seen.contains(&report) && seen.contains(&deep));
    assert!(
        seen.contains(&lead),
        "a manager always sees their own record"
    );
    assert!(!seen.contains(&outsider));

    assert!(
        hrms_store::workers::get_worker(&o.store, &m, deep)
            .await
            .is_ok()
    );
    assert!(is_forbidden(
        &hrms_store::workers::get_worker(&o.store, &m, outsider).await
    ));
}

#[tokio::test]
async fn department_and_location_scopes_add_workers() {
    let o = org().await;
    let lead = worker(&o, "Lead", None, None).await;
    let dept = hrms_store::departments::create_department(
        &o.store,
        &o.owner,
        NewDepartment {
            name: "Kitchen".into(),
            code: None,
            parent_id: None,
        },
    )
    .await
    .unwrap()
    .id;
    let in_dept = worker(&o, "Cook", None, Some(dept)).await;
    let elsewhere = worker(&o, "Clerk", None, None).await;
    let m = person(&o, Some(lead), &[AccessRole::Manager]).await;
    assert!(!scope_of(&o.store, &m).await.unwrap().contains(&in_dept));

    grant_scope(&o, &m, ScopeKind::Department, dept).await;
    let scope = scope_of(&o.store, &m).await.unwrap();
    assert!(scope.contains(&in_dept));
    assert!(!scope.contains(&elsewhere));
    assert!(
        hrms_store::workers::get_worker(&o.store, &m, in_dept)
            .await
            .is_ok()
    );

    // Workers homed at the location are in scope once the location is granted.
    let homed = worker(&o, "Host", None, None).await;
    grant_scope(&o, &m, ScopeKind::WorkLocation, o.location).await;
    assert!(scope_of(&o.store, &m).await.unwrap().contains(&homed));
}

#[tokio::test]
async fn legal_employer_scope_and_empty_scope() {
    let o = org().await;
    // A scoped manager with no linked worker and no rows has an empty scope.
    let nobody = person(&o, None, &[AccessRole::Manager]).await;
    let w = worker(&o, "Ada", None, None).await;
    assert_eq!(scope_of(&o.store, &nobody).await, Some(HashSet::new()));
    assert!(listed_ids(&o.store, &nobody).await.is_empty());
    assert!(is_forbidden(
        &hrms_store::workers::get_worker(&o.store, &nobody, w).await
    ));

    grant_scope(&o, &nobody, ScopeKind::LegalEmployer, o.employer).await;
    assert!(listed_ids(&o.store, &nobody).await.contains(&w));
}

#[tokio::test]
async fn unscoped_roles_are_unrestricted() {
    let o = org().await;
    let lead = worker(&o, "Lead", None, None).await;
    let outsider = worker(&o, "Outsider", None, None).await;
    // HR plus Manager lifts the scope.
    let hr_mgr = person(&o, Some(lead), &[AccessRole::HrAdmin, AccessRole::Manager]).await;
    assert_eq!(scope_of(&o.store, &hr_mgr).await, None);
    assert!(listed_ids(&o.store, &hr_mgr).await.contains(&outsider));
    assert!(
        hrms_store::workers::get_worker(&o.store, &hr_mgr, outsider)
            .await
            .is_ok()
    );
    // The organization owner is unrestricted too.
    assert_eq!(scope_of(&o.store, &o.owner).await, None);
}

#[tokio::test]
async fn scoped_manager_cannot_request_an_action_for_an_outside_worker() {
    let o = org().await;
    let lead = worker(&o, "Lead", None, None).await;
    let report = worker(&o, "Report", Some(lead), None).await;
    let outsider = worker(&o, "Outsider", None, None).await;
    let m = person(&o, Some(lead), &[AccessRole::Manager]).await;
    let hire = |w: Uuid| NewPersonnelAction {
        worker_id: w,
        action_type: ActionType::Hire,
        effective_date: day("2027-02-01"),
        reason_code: "new_hire".into(),
        notes: None,
        change: EmploymentChange {
            status: Some(WorkerStatus::Active),
            start_date: Some(Some(day("2027-02-01"))),
            ..Default::default()
        },
    };
    let refused = hrms_store::personnel_actions::request_action(&o.store, &m, hire(outsider)).await;
    assert!(
        matches!(refused, Err(Error::Forbidden(ref msg)) if msg.contains("outside your scope"))
    );
    assert!(
        hrms_store::personnel_actions::request_action(&o.store, &m, hire(report))
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn scoped_manager_cannot_approve_an_outside_timesheet() {
    let o = org().await;
    let lead = worker(&o, "Lead", None, None).await;
    let report = worker(&o, "Report", Some(lead), None).await;
    let outsider = worker(&o, "Outsider", None, None).await;
    let schedule = hrms_store::pay_periods::create_pay_schedule(
        &o.store,
        &o.owner,
        NewPaySchedule {
            legal_employer_id: o.employer,
            name: "Semi-monthly".into(),
            frequency: Frequency::SemiMonthly,
            anchor_start: day("2026-01-01"),
            pay_day_offset_days: 5,
        },
    )
    .await
    .unwrap()
    .id;
    let today = chrono::Utc::now().date_naive();
    let period = hrms_store::pay_periods::period_for(
        &o.store,
        &Actor::system(o.owner.organization_id),
        schedule,
        today,
    )
    .await
    .unwrap();
    let m = person(&o, Some(lead), &[AccessRole::Manager]).await;

    let mut sheets = Vec::new();
    for w in [outsider, report] {
        let view = hrms_store::timesheets::get_or_create(&o.store, &o.owner, w, period.id)
            .await
            .unwrap();
        let worker_actor = person(&o, Some(w), &[AccessRole::Employee]).await;
        let submitted = hrms_store::timesheets::submit(&o.store, &worker_actor, view.timesheet.id)
            .await
            .unwrap();
        sheets.push(submitted.id);
    }
    let refused = hrms_store::timesheets::approve(&o.store, &m, sheets[0]).await;
    assert!(is_forbidden(&refused), "{refused:?}");
    assert!(
        hrms_store::timesheets::approve(&o.store, &m, sheets[1])
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn scoped_manager_cannot_approve_an_outside_time_off_request() {
    let o = org().await;
    let lead = worker(&o, "Lead", None, None).await;
    let report = worker(&o, "Report", Some(lead), None).await;
    let outsider = worker(&o, "Outsider", None, None).await;
    for w in [outsider, report] {
        hrms_store::time_off::adjust_balance(
            &o.store,
            &o.owner,
            w,
            AdjustBalance {
                type_id: o.vacation,
                minutes: 4800,
                note: "Starting balance".into(),
            },
        )
        .await
        .unwrap();
    }
    let request = |w: Uuid| {
        let store = o.store.clone();
        let owner = o.owner.clone();
        let vacation = o.vacation;
        async move {
            hrms_store::time_off_requests::create_time_off_request(
                &store,
                &owner,
                NewTimeOffRequest {
                    worker_id: w,
                    type_id: vacation,
                    days: vec![DayPart {
                        date: day("2027-03-01"),
                        minutes: 480,
                    }],
                    note: None,
                },
            )
            .await
            .unwrap()
            .request
            .id
        }
    };
    let outside_req = request(outsider).await;
    let inside_req = request(report).await;
    let m = person(&o, Some(lead), &[AccessRole::Manager]).await;
    let approve = ApproveTimeOffRequest {
        allow_negative: false,
        note: None,
    };
    let refused = hrms_store::time_off_requests::approve_time_off_request(
        &o.store,
        &m,
        outside_req,
        approve.clone(),
    )
    .await;
    assert!(is_forbidden(&refused), "{refused:?}");
    assert!(
        hrms_store::time_off_requests::approve_time_off_request(&o.store, &m, inside_req, approve)
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn scope_grants_are_managed_by_users_manage_only() {
    let o = org().await;
    let lead = worker(&o, "Lead", None, None).await;
    let m = person(&o, Some(lead), &[AccessRole::Manager]).await;
    let granted = hrms_store::scopes::add_user_scope(
        &o.store,
        &m,
        m.user_id,
        NewUserScope {
            kind: ScopeKind::LegalEmployer,
            ref_id: o.employer,
        },
    )
    .await;
    assert!(is_forbidden(&granted));
    let listed = hrms_store::scopes::list_user_scopes(&o.store, &m, m.user_id).await;
    assert!(is_forbidden(&listed));
}

#[tokio::test]
async fn scope_grants_validate_and_can_be_removed() {
    let o = org().await;
    let lead = worker(&o, "Lead", None, None).await;
    let m = person(&o, Some(lead), &[AccessRole::Manager]).await;
    let add = |kind, ref_id| {
        hrms_store::scopes::add_user_scope(
            &o.store,
            &o.owner,
            m.user_id,
            NewUserScope { kind, ref_id },
        )
    };

    let missing = add(ScopeKind::Department, new_id()).await;
    assert!(matches!(missing, Err(Error::Validation(ref f)) if f[0].field == "ref_id"));

    let granted = add(ScopeKind::LegalEmployer, o.employer).await.unwrap();
    assert_eq!(granted.kind, ScopeKind::LegalEmployer);
    let duplicate = add(ScopeKind::LegalEmployer, o.employer).await;
    assert!(matches!(duplicate, Err(Error::Conflict(_))));
    assert_eq!(
        hrms_store::scopes::list_user_scopes(&o.store, &o.owner, m.user_id)
            .await
            .unwrap()
            .len(),
        1
    );

    hrms_store::scopes::remove_user_scope(&o.store, &o.owner, granted.id)
        .await
        .unwrap();
    assert!(scope_of(&o.store, &m).await.unwrap().is_empty());
    assert!(matches!(
        hrms_store::scopes::remove_user_scope(&o.store, &o.owner, granted.id).await,
        Err(Error::NotFound(_))
    ));
}

#[tokio::test]
async fn agent_tokens_cannot_grant_scopes() {
    let o = org().await;
    let lead = worker(&o, "Lead", None, None).await;
    let m = person(&o, Some(lead), &[AccessRole::Manager]).await;
    let agent_token = create_token(
        &o.store,
        &o.owner,
        o.owner.user_id,
        "agent",
        ActorType::Agent,
    )
    .await
    .unwrap();
    let agent = authenticate(&o.store, &agent_token).await.unwrap();
    let r = hrms_store::scopes::add_user_scope(
        &o.store,
        &agent,
        m.user_id,
        NewUserScope {
            kind: ScopeKind::LegalEmployer,
            ref_id: o.employer,
        },
    )
    .await;
    assert!(is_forbidden(&r));
}

#[tokio::test]
async fn other_organization_scopes_are_invisible() {
    let o = org().await;
    let lead = worker(&o, "Lead", None, None).await;
    let m = person(&o, Some(lead), &[AccessRole::Manager]).await;
    grant_scope(&o, &m, ScopeKind::LegalEmployer, o.employer).await;

    let other = org().await;
    let r = hrms_store::scopes::list_user_scopes(&other.store, &other.owner, m.user_id).await;
    assert!(matches!(r, Err(Error::NotFound(_))));
}
