//! WP-211: onboarding checklists, tasks, form answers and the new-hire report (PRD §6.5).
//!
//! Lock rule: the in-memory test store has one connection. Never hold a connection or transaction
//! while calling a service that opens its own (`workers::set_sensitive`, `workers::update_worker_profile`,
//! `workers::get_sensitive`). Reads use a short-lived pool connection that is dropped first.
use std::collections::HashMap;

use chrono::{DateTime, NaiveDate, Utc};
use hrms_core::auth::{Actor, Permission};
use hrms_core::forms;
use hrms_core::ids::new_id;
use hrms_core::notifications::NewNotification;
use hrms_core::onboarding::*;
use hrms_core::organization::Address;
use hrms_core::rules::{self, Assignee, RequirementKind};
use hrms_core::validate::is_us_state;
use hrms_core::workers::{SensitivePatch, TinType, UpdateWorkerProfile, WorkerType};
use hrms_core::{Error, FieldError, Result};
use serde_json::{Map, Value, json};
use uuid::Uuid;

use crate::Store;
use crate::audit;
use crate::db::{Tx, db_err, now};
use crate::notifications::{notify, notify_permission_holders};
use crate::workers;

const CHECKLIST: &str = "onboarding_checklist";
const TASK: &str = "onboarding_task";
const WORKER: &str = "worker";

/// Kind of the in-app and email reminder for overdue tasks.
const OVERDUE_KIND: &str = "onboarding_overdue";

// ---------- rows ----------

#[derive(sqlx::FromRow)]
struct ChecklistRow {
    id: Uuid,
    organization_id: Uuid,
    worker_id: Uuid,
    status: String,
    start_date: NaiveDate,
    state: String,
    created_by: Uuid,
    created_at: DateTime<Utc>,
    completed_at: Option<DateTime<Utc>>,
}

impl TryFrom<ChecklistRow> for Checklist {
    type Error = Error;
    fn try_from(r: ChecklistRow) -> Result<Self> {
        Ok(Checklist {
            id: r.id,
            organization_id: r.organization_id,
            worker_id: r.worker_id,
            status: ChecklistStatus::parse(&r.status).ok_or_else(|| bad_value("status"))?,
            start_date: r.start_date,
            state: r.state,
            created_by: r.created_by,
            created_at: r.created_at,
            completed_at: r.completed_at,
            tasks: Vec::new(),
        })
    }
}

#[derive(sqlx::FromRow)]
struct TaskRow {
    id: Uuid,
    organization_id: Uuid,
    checklist_id: Uuid,
    worker_id: Uuid,
    position: i64,
    key: String,
    title: String,
    kind: String,
    assignee: String,
    required: bool,
    due_date: Option<NaiveDate>,
    form_key: Option<String>,
    policy_id: Option<Uuid>,
    document_id: Option<Uuid>,
    status: String,
    completed_by: Option<Uuid>,
    completed_at: Option<DateTime<Utc>>,
    note: Option<String>,
    source: Option<String>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl TryFrom<TaskRow> for Task {
    type Error = Error;
    fn try_from(r: TaskRow) -> Result<Self> {
        Ok(Task {
            id: r.id,
            organization_id: r.organization_id,
            checklist_id: r.checklist_id,
            worker_id: r.worker_id,
            position: r.position,
            key: r.key,
            title: r.title,
            kind: TaskKind::parse(&r.kind).ok_or_else(|| bad_value("kind"))?,
            assignee: parse_assignee(&r.assignee).ok_or_else(|| bad_value("assignee"))?,
            required: r.required,
            due_date: r.due_date,
            form_key: r.form_key,
            policy_id: r.policy_id,
            document_id: r.document_id,
            status: TaskStatus::parse(&r.status).ok_or_else(|| bad_value("status"))?,
            completed_by: r.completed_by,
            completed_at: r.completed_at,
            note: r.note,
            source: r.source,
            created_at: r.created_at,
            updated_at: r.updated_at,
        })
    }
}

fn bad_value(column: &str) -> Error {
    Error::internal(format!("onboarding row has an unknown {column}"))
}

#[derive(sqlx::FromRow)]
struct WorkerLite {
    worker_type: String,
    legal_employer_id: Uuid,
    home_location_id: Option<Uuid>,
    legal_first_name: String,
    legal_last_name: String,
    preferred_name: Option<String>,
}

impl WorkerLite {
    fn display_name(&self) -> String {
        match &self.preferred_name {
            Some(p) => p.clone(),
            None => format!("{} {}", self.legal_first_name, self.legal_last_name),
        }
    }
}

#[derive(sqlx::FromRow)]
struct ReportRow {
    id: Uuid,
    legal_first_name: String,
    legal_last_name: String,
    start_date: NaiveDate,
    address_line1: Option<String>,
    address_line2: Option<String>,
    address_city: Option<String>,
    address_state: Option<String>,
    address_postal_code: Option<String>,
    loc_state: Option<String>,
    emp_name: String,
    emp_ein: Option<String>,
    emp_line1: String,
    emp_line2: Option<String>,
    emp_city: String,
    emp_state: String,
    emp_postal_code: String,
}

#[derive(sqlx::FromRow)]
struct OverdueRow {
    worker_id: Uuid,
    email: Option<String>,
    user_id: Option<Uuid>,
}

// ---------- shared reads (take a connection, never open a transaction) ----------

async fn fetch_worker(
    conn: &mut sqlx::sqlite::SqliteConnection,
    org: Uuid,
    id: Uuid,
) -> Result<WorkerLite> {
    sqlx::query_as::<_, WorkerLite>(
        "SELECT worker_type, legal_employer_id, home_location_id, legal_first_name, legal_last_name, preferred_name
         FROM workers WHERE organization_id = ? AND id = ?",
    )
    .bind(org)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)?
    .ok_or(Error::NotFound(WORKER))
}

/// The state the rules apply to: the home location's state, else the legal employer's.
async fn worker_state(
    conn: &mut sqlx::sqlite::SqliteConnection,
    org: Uuid,
    w: &WorkerLite,
) -> Result<String> {
    if let Some(loc) = w.home_location_id {
        let found: Option<(String,)> = sqlx::query_as(
            "SELECT address_state FROM work_locations WHERE organization_id = ? AND id = ?",
        )
        .bind(org)
        .bind(loc)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db_err)?;
        if let Some((state,)) = found {
            return Ok(state);
        }
    }
    let (state,): (String,) = sqlx::query_as(
        "SELECT address_state FROM legal_employers WHERE organization_id = ? AND id = ?",
    )
    .bind(org)
    .bind(w.legal_employer_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)?
    .ok_or(Error::NotFound("legal_employer"))?;
    Ok(state)
}

/// Active and inactive employees in the organization (E-Verify threshold count).
async fn employee_count(conn: &mut sqlx::sqlite::SqliteConnection, org: Uuid) -> Result<u32> {
    let (count,): (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM workers WHERE organization_id = ? AND worker_type = 'employee'
         AND status IN ('active', 'inactive')",
    )
    .bind(org)
    .fetch_one(&mut *conn)
    .await
    .map_err(db_err)?;
    Ok(u32::try_from(count).unwrap_or(u32::MAX))
}

async fn fetch_open_checklist_id(
    conn: &mut sqlx::sqlite::SqliteConnection,
    org: Uuid,
    worker_id: Uuid,
) -> Result<Option<Uuid>> {
    let row: Option<(Uuid,)> = sqlx::query_as(
        "SELECT id FROM onboarding_checklists WHERE organization_id = ? AND worker_id = ? AND status = 'open'",
    )
    .bind(org)
    .bind(worker_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)?;
    Ok(row.map(|(id,)| id))
}

/// Status and worker of a checklist.
async fn fetch_checklist_head(
    conn: &mut sqlx::sqlite::SqliteConnection,
    org: Uuid,
    id: Uuid,
) -> Result<(ChecklistStatus, Uuid)> {
    let (status, worker_id): (String, Uuid) = sqlx::query_as(
        "SELECT status, worker_id FROM onboarding_checklists WHERE organization_id = ? AND id = ?",
    )
    .bind(org)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)?
    .ok_or(Error::NotFound(CHECKLIST))?;
    Ok((
        ChecklistStatus::parse(&status).ok_or_else(|| bad_value("status"))?,
        worker_id,
    ))
}

async fn fetch_tasks(
    conn: &mut sqlx::sqlite::SqliteConnection,
    org: Uuid,
    checklist_id: Uuid,
) -> Result<Vec<Task>> {
    let rows = sqlx::query_as::<_, TaskRow>(
        "SELECT id, organization_id, checklist_id, worker_id, position, key, title, kind, assignee, required,
         due_date, form_key, policy_id, document_id, status, completed_by, completed_at, note, source,
         created_at, updated_at
         FROM onboarding_tasks WHERE organization_id = ? AND checklist_id = ? ORDER BY position",
    )
    .bind(org)
    .bind(checklist_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;
    rows.into_iter().map(Task::try_from).collect()
}

async fn fetch_checklist(
    conn: &mut sqlx::sqlite::SqliteConnection,
    org: Uuid,
    id: Uuid,
) -> Result<Checklist> {
    let row = sqlx::query_as::<_, ChecklistRow>(
        "SELECT id, organization_id, worker_id, status, start_date, state, created_by, created_at, completed_at
         FROM onboarding_checklists WHERE organization_id = ? AND id = ?",
    )
    .bind(org)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)?
    .ok_or(Error::NotFound(CHECKLIST))?;
    let mut checklist = Checklist::try_from(row)?;
    checklist.tasks = fetch_tasks(conn, org, id).await?;
    Ok(checklist)
}

async fn fetch_task(
    conn: &mut sqlx::sqlite::SqliteConnection,
    org: Uuid,
    id: Uuid,
) -> Result<Task> {
    let row = sqlx::query_as::<_, TaskRow>(
        "SELECT id, organization_id, checklist_id, worker_id, position, key, title, kind, assignee, required,
         due_date, form_key, policy_id, document_id, status, completed_by, completed_at, note, source,
         created_at, updated_at
         FROM onboarding_tasks WHERE organization_id = ? AND id = ?",
    )
    .bind(org)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)?
    .ok_or(Error::NotFound(TASK))?;
    Task::try_from(row)
}

/// The user signed in as this worker, if there is one.
async fn worker_user_id(
    conn: &mut sqlx::sqlite::SqliteConnection,
    org: Uuid,
    worker_id: Uuid,
) -> Result<Option<Uuid>> {
    let row: Option<(Uuid,)> = sqlx::query_as(
        "SELECT id FROM users WHERE organization_id = ? AND worker_id = ? AND active = 1
         ORDER BY created_at, id LIMIT 1",
    )
    .bind(org)
    .bind(worker_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)?;
    Ok(row.map(|(id,)| id))
}

/// Published policies that must be acknowledged at onboarding and apply to this worker type.
async fn required_policies(
    conn: &mut sqlx::sqlite::SqliteConnection,
    org: Uuid,
    worker_type: WorkerType,
) -> Result<Vec<(Uuid, String)>> {
    let rows: Vec<(Uuid, String, String)> = sqlx::query_as(
        "SELECT id, title, worker_types FROM policies
         WHERE organization_id = ? AND status = 'published' AND required_at_onboarding = 1
         ORDER BY title, id",
    )
    .bind(org)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;
    let mut out = Vec::new();
    for (id, title, types) in rows {
        let types: Vec<String> = serde_json::from_str(&types).map_err(Error::internal)?;
        if types.iter().any(|t| t == worker_type.as_str()) {
            out.push((id, title));
        }
    }
    Ok(out)
}

async fn insert_checklist(conn: &mut sqlx::sqlite::SqliteConnection, c: &Checklist) -> Result<()> {
    sqlx::query(
        "INSERT INTO onboarding_checklists (id, organization_id, worker_id, status, start_date, state,
         created_by, created_at, completed_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(c.id)
    .bind(c.organization_id)
    .bind(c.worker_id)
    .bind(c.status.as_str())
    .bind(c.start_date)
    .bind(&c.state)
    .bind(c.created_by)
    .bind(c.created_at)
    .bind(c.completed_at)
    .execute(&mut *conn)
    .await
    .map_err(db_err)?;
    Ok(())
}

async fn insert_task(conn: &mut sqlx::sqlite::SqliteConnection, t: &Task) -> Result<()> {
    sqlx::query(
        "INSERT INTO onboarding_tasks (id, organization_id, checklist_id, worker_id, position, key, title, kind,
         assignee, required, due_date, form_key, policy_id, document_id, status, completed_by, completed_at,
         note, source, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(t.id)
    .bind(t.organization_id)
    .bind(t.checklist_id)
    .bind(t.worker_id)
    .bind(t.position)
    .bind(&t.key)
    .bind(&t.title)
    .bind(t.kind.as_str())
    .bind(assignee_str(t.assignee))
    .bind(t.required)
    .bind(t.due_date)
    .bind(&t.form_key)
    .bind(t.policy_id)
    .bind(t.document_id)
    .bind(t.status.as_str())
    .bind(t.completed_by)
    .bind(t.completed_at)
    .bind(&t.note)
    .bind(&t.source)
    .bind(t.created_at)
    .bind(t.updated_at)
    .execute(&mut *conn)
    .await
    .map_err(db_err)?;
    Ok(())
}

/// Permission and assignee rule for completing a task.
fn authorize_task(actor: &Actor, task: &Task) -> Result<()> {
    match task.assignee {
        Assignee::Worker if actor.is_self(task.worker_id) && actor.is_human() => Ok(()),
        _ => actor.require(Permission::OnboardingManage),
    }
}

fn ensure_open(status: ChecklistStatus) -> Result<()> {
    if status == ChecklistStatus::Open {
        Ok(())
    } else {
        Err(Error::Conflict("checklist is not open".into()))
    }
}

fn ensure_task_open(task: &Task) -> Result<()> {
    if is_closed(task.status) {
        Err(Error::Conflict("task is already closed".into()))
    } else {
        Ok(())
    }
}

// ---------- generation ----------

/// Generates a checklist for a worker. `OnboardingManage`. Refuses (Conflict) when the worker already
/// has an open checklist.
pub async fn generate_checklist(
    store: &Store,
    actor: &Actor,
    worker_id: Uuid,
    start_date: NaiveDate,
) -> Result<Checklist> {
    actor.require(Permission::OnboardingManage)?;
    let mut tx = store.begin().await?;
    let checklist = generate_checklist_in_tx(store, &mut tx, actor, worker_id, start_date).await?;
    tx.commit().await.map_err(db_err)?;
    Ok(checklist)
}

/// Same as `generate_checklist`, inside the caller's transaction (offers, WP-210). Checks
/// `OnboardingManage` itself. The store is not used for writes here.
pub async fn generate_checklist_in_tx(
    _store: &Store,
    tx: &mut Tx,
    actor: &Actor,
    worker_id: Uuid,
    start_date: NaiveDate,
) -> Result<Checklist> {
    actor.require(Permission::OnboardingManage)?;
    validate_new_checklist(&NewChecklist { start_date })?;
    let org = actor.organization_id;
    let worker = fetch_worker(tx, org, worker_id).await?;
    let worker_type =
        WorkerType::parse(&worker.worker_type).ok_or_else(|| bad_value("worker_type"))?;
    if fetch_open_checklist_id(tx, org, worker_id).await?.is_some() {
        return Err(Error::Conflict(
            "worker already has an open onboarding checklist".into(),
        ));
    }
    let state = worker_state(tx, org, &worker).await?;
    let count = employee_count(tx, org).await?;

    let id = new_id();
    let t = now();
    let mut tasks: Vec<Task> = Vec::new();
    let push = |tasks: &mut Vec<Task>, draft: TaskDraft| {
        let position = i64::try_from(tasks.len()).unwrap_or(i64::MAX);
        tasks.push(Task {
            id: new_id(),
            organization_id: org,
            checklist_id: id,
            worker_id,
            position,
            key: draft.key,
            title: draft.title,
            kind: draft.kind,
            assignee: draft.assignee,
            required: draft.required,
            due_date: draft.due_date,
            form_key: draft.form_key,
            policy_id: draft.policy_id,
            document_id: None,
            status: TaskStatus::Open,
            completed_by: None,
            completed_at: None,
            note: None,
            source: draft.source,
            created_at: t,
            updated_at: t,
        });
    };
    for req in rules::onboarding_requirements(worker_type, &state, count) {
        let kind = match req.kind {
            RequirementKind::Form => TaskKind::Form,
            RequirementKind::Upload => TaskKind::Upload,
            RequirementKind::Employer => TaskKind::Employer,
        };
        let form_key = req
            .form_key
            .map(str::to_string)
            .or_else(|| (req.kind == RequirementKind::Employer).then(|| req.key.to_string()));
        push(
            &mut tasks,
            TaskDraft {
                key: req.key.into(),
                title: req.title.into(),
                kind,
                assignee: req.assignee,
                required: req.required,
                due_date: rules::due_date(req.due, start_date),
                form_key,
                policy_id: None,
                source: Some(req.source.into()),
            },
        );
    }
    for (policy_id, title) in required_policies(tx, org, worker_type).await? {
        push(
            &mut tasks,
            TaskDraft {
                key: format!("policy:{policy_id}"),
                title,
                kind: TaskKind::Acknowledgement,
                assignee: Assignee::Worker,
                required: true,
                due_date: Some(start_date),
                form_key: None,
                policy_id: Some(policy_id),
                source: None,
            },
        );
    }

    let checklist = Checklist {
        id,
        organization_id: org,
        worker_id,
        status: ChecklistStatus::Open,
        start_date,
        state: state.clone(),
        created_by: actor.user_id,
        created_at: t,
        completed_at: None,
        tasks,
    };
    insert_checklist(tx, &checklist).await?;
    for task in &checklist.tasks {
        insert_task(tx, task).await?;
    }
    if let Some(user_id) = worker_user_id(tx, org, worker_id).await? {
        notify(
            tx,
            NewNotification {
                organization_id: org,
                user_id: Some(user_id),
                email_to: None,
                kind: "onboarding_ready".into(),
                title: "Your onboarding checklist is ready".into(),
                body: format!("Complete your onboarding tasks before {start_date}."),
                link: Some("/me/onboarding".into()),
            },
        )
        .await?;
    }
    audit::record(
        tx,
        actor,
        "create",
        CHECKLIST,
        id,
        None::<&()>,
        Some(&json!({
            "worker_id": worker_id,
            "start_date": start_date,
            "state": state,
            "task_count": checklist.tasks.len(),
        })),
    )
    .await?;
    Ok(checklist)
}

/// The fields a generated task is built from.
struct TaskDraft {
    key: String,
    title: String,
    kind: TaskKind,
    assignee: Assignee,
    required: bool,
    due_date: Option<NaiveDate>,
    form_key: Option<String>,
    policy_id: Option<Uuid>,
    source: Option<String>,
}

// ---------- completing and waiving ----------

/// Completes a task. Permission: the assigned worker (a person, for themself) or `OnboardingManage`
/// for employer tasks. Form answers are encrypted; direct deposit also writes the bank details and
/// personal info also updates the worker profile, both through the workers module.
pub async fn complete_task(
    store: &Store,
    actor: &Actor,
    task_id: Uuid,
    input: CompleteTask,
) -> Result<Task> {
    validate_complete_task(&input)?;
    let org = actor.organization_id;

    // Phase 1: read and check. The connection is dropped before any service opens a transaction.
    let mut side = Side::default();
    let (task, answers) = {
        let mut conn = store.pool.acquire().await.map_err(db_err)?;
        let task = fetch_task(&mut conn, org, task_id).await?;
        let (status, _) = fetch_checklist_head(&mut conn, org, task.checklist_id).await?;
        ensure_open(status)?;
        ensure_task_open(&task)?;
        authorize_task(actor, &task)?;
        let answers = match task.kind {
            TaskKind::Acknowledgement => return Err(acknowledgement_error()),
            TaskKind::Upload => {
                let doc_id = input.document_id.ok_or_else(|| {
                    Error::Validation(vec![FieldError::new("document_id", "is required")])
                })?;
                let doc: Option<(Option<Uuid>, Option<DateTime<Utc>>)> = sqlx::query_as(
                    "SELECT worker_id, archived_at FROM documents WHERE organization_id = ? AND id = ?",
                )
                .bind(org)
                .bind(doc_id)
                .fetch_optional(&mut *conn)
                .await
                .map_err(db_err)?;
                match doc {
                    Some((Some(w), None)) if w == task.worker_id => {}
                    _ => {
                        return Err(Error::Validation(vec![FieldError::new(
                            "document_id",
                            "must be a document on file for this worker",
                        )]));
                    }
                }
                None
            }
            TaskKind::Form | TaskKind::Employer if task.form_key.is_some() => {
                let key = task.form_key.clone().unwrap_or_default();
                let def = forms::form(&key)
                    .ok_or_else(|| Error::internal(format!("no form named {key}")))?;
                let answers = input.answers.clone().ok_or_else(|| {
                    Error::Validation(vec![FieldError::new("answers", "is required")])
                })?;
                forms::validate_answers(def, &answers)?;
                if def.attestation.is_some() && input.attest != Some(true) {
                    return Err(Error::Validation(vec![FieldError::new(
                        "attest",
                        "must be true to complete this form",
                    )]));
                }
                if def.key == "i9_section1" && !actor.is_self(task.worker_id) {
                    actor.require(Permission::ConfidentialAccess)?;
                }
                match def.key {
                    "direct_deposit" => {
                        side.bank = Some(SensitivePatch {
                            bank_routing: Some(text_of(&answers, "bank_routing")),
                            bank_account: Some(text_of(&answers, "bank_account")),
                            ..Default::default()
                        });
                    }
                    "personal_info" => {
                        side.profile = Some(UpdateWorkerProfile {
                            legal_first_name: text_of(&answers, "legal_first_name"),
                            legal_last_name: text_of(&answers, "legal_last_name"),
                            preferred_name: Some(text_of(&answers, "preferred_name")),
                            phone: Some(text_of(&answers, "phone")),
                            address: Some(Some(Address {
                                line1: text_of(&answers, "address_line1").unwrap_or_default(),
                                line2: text_of(&answers, "address_line2"),
                                city: text_of(&answers, "city").unwrap_or_default(),
                                state: text_of(&answers, "state").unwrap_or_default(),
                                postal_code: text_of(&answers, "postal_code").unwrap_or_default(),
                            })),
                            ..Default::default()
                        });
                    }
                    _ => {}
                }
                Some(answers)
            }
            _ => None,
        };
        (task, answers)
    };

    // Phase 2: side effects through the workers module (each opens its own transaction).
    if let Some(patch) = side.bank {
        workers::set_sensitive(store, actor, task.worker_id, patch).await?;
    }
    if let Some(profile) = side.profile {
        workers::update_worker_profile(store, actor, task.worker_id, profile).await?;
    }

    // Phase 3: write the completion, audit it and close the checklist if it is now complete.
    let data_enc = answers
        .as_ref()
        .map(|a| {
            let json = serde_json::to_string(a).map_err(Error::internal)?;
            store.crypto.encrypt_str(&json)
        })
        .transpose()?;
    let document_id = match task.kind {
        TaskKind::Upload => input.document_id,
        _ => None,
    };
    let mut tx = store.begin().await?;
    let current = fetch_task(&mut tx, org, task_id).await?;
    ensure_task_open(&current)?;
    let (status, _) = fetch_checklist_head(&mut tx, org, task.checklist_id).await?;
    ensure_open(status)?;
    let t = now();
    sqlx::query(
        "UPDATE onboarding_tasks SET status = 'done', completed_by = ?, completed_at = ?, note = ?,
         data_enc = COALESCE(?, data_enc), document_id = COALESCE(?, document_id), updated_at = ?
         WHERE organization_id = ? AND id = ?",
    )
    .bind(actor.user_id)
    .bind(t)
    .bind(&input.note)
    .bind(data_enc)
    .bind(document_id)
    .bind(t)
    .bind(org)
    .bind(task_id)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    audit::record(
        &mut tx,
        actor,
        "complete",
        TASK,
        task_id,
        None::<&()>,
        Some(&json!({"task_id": task_id, "key": task.key, "status": "done"})),
    )
    .await?;
    finish_if_complete(&mut tx, actor, task.checklist_id).await?;
    let out = fetch_task(&mut tx, org, task_id).await?;
    tx.commit().await.map_err(db_err)?;
    Ok(out)
}

/// Side effects collected while checking a completion.
#[derive(Default)]
struct Side {
    bank: Option<SensitivePatch>,
    profile: Option<UpdateWorkerProfile>,
}

/// A string answer, trimmed, or `None` when absent or blank.
fn text_of(answers: &Map<String, Value>, key: &str) -> Option<String> {
    answers
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// Marks a task waived. `OnboardingManage`. The note is required.
pub async fn waive_task(store: &Store, actor: &Actor, task_id: Uuid, note: String) -> Result<Task> {
    actor.require(Permission::OnboardingManage)?;
    validate_waive(&note)?;
    let org = actor.organization_id;
    let mut tx = store.begin().await?;
    let task = fetch_task(&mut tx, org, task_id).await?;
    let (status, _) = fetch_checklist_head(&mut tx, org, task.checklist_id).await?;
    ensure_open(status)?;
    ensure_task_open(&task)?;
    let t = now();
    sqlx::query(
        "UPDATE onboarding_tasks SET status = 'waived', note = ?, completed_by = ?, completed_at = ?, updated_at = ?
         WHERE organization_id = ? AND id = ?",
    )
    .bind(note.trim())
    .bind(actor.user_id)
    .bind(t)
    .bind(t)
    .bind(org)
    .bind(task_id)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;
    audit::record(
        &mut tx,
        actor,
        "waive",
        TASK,
        task_id,
        None::<&()>,
        Some(&json!({"task_id": task_id, "key": task.key, "status": "waived"})),
    )
    .await?;
    finish_if_complete(&mut tx, actor, task.checklist_id).await?;
    let out = fetch_task(&mut tx, org, task_id).await?;
    tx.commit().await.map_err(db_err)?;
    Ok(out)
}

/// Marks the checklist complete once every required task is done or waived, and tells the people
/// who manage onboarding. Runs inside the caller's transaction.
async fn finish_if_complete(tx: &mut Tx, actor: &Actor, checklist_id: Uuid) -> Result<()> {
    let org = actor.organization_id;
    let checklist = fetch_checklist(tx, org, checklist_id).await?;
    if checklist.status != ChecklistStatus::Open || !all_required_closed(&checklist.tasks) {
        return Ok(());
    }
    let t = now();
    sqlx::query(
        "UPDATE onboarding_checklists SET status = 'complete', completed_at = ? WHERE organization_id = ? AND id = ?",
    )
    .bind(t)
    .bind(org)
    .bind(checklist_id)
    .execute(&mut **tx)
    .await
    .map_err(db_err)?;
    audit::record(
        tx,
        actor,
        "complete",
        CHECKLIST,
        checklist_id,
        None::<&()>,
        Some(&json!({"status": "complete"})),
    )
    .await?;
    let worker = fetch_worker(tx, org, checklist.worker_id).await?;
    notify_permission_holders(
        tx,
        org,
        Permission::OnboardingManage,
        "onboarding_complete",
        &format!("Onboarding complete for {}", worker.display_name()),
        "Every required onboarding task is done or waived.",
        Some("/onboarding"),
    )
    .await
}

/// Adds a custom task to an open checklist. `OnboardingManage`.
pub async fn add_task(
    store: &Store,
    actor: &Actor,
    checklist_id: Uuid,
    title: String,
    assignee: Assignee,
    due_date: Option<NaiveDate>,
    required: bool,
) -> Result<Task> {
    actor.require(Permission::OnboardingManage)?;
    validate_new_task(&NewTask {
        title: title.clone(),
        assignee,
        due_date,
        required: Some(required),
    })?;
    let org = actor.organization_id;
    let mut tx = store.begin().await?;
    let (status, worker_id) = fetch_checklist_head(&mut tx, org, checklist_id).await?;
    ensure_open(status)?;
    let (next,): (i64,) = sqlx::query_as(
        "SELECT COALESCE(MAX(position), -1) + 1 FROM onboarding_tasks WHERE organization_id = ? AND checklist_id = ?",
    )
    .bind(org)
    .bind(checklist_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(db_err)?;
    let id = new_id();
    let t = now();
    let task = Task {
        id,
        organization_id: org,
        checklist_id,
        worker_id,
        position: next,
        key: format!("custom:{id}"),
        title: title.trim().to_string(),
        kind: TaskKind::Custom,
        assignee,
        required,
        due_date,
        form_key: None,
        policy_id: None,
        document_id: None,
        status: TaskStatus::Open,
        completed_by: None,
        completed_at: None,
        note: None,
        source: None,
        created_at: t,
        updated_at: t,
    };
    insert_task(&mut tx, &task).await?;
    audit::record(&mut tx, actor, "create", TASK, id, None::<&()>, Some(&task)).await?;
    tx.commit().await.map_err(db_err)?;
    Ok(task)
}

// ---------- reads ----------

/// The worker's latest checklist with its tasks. Self, or `OnboardingRead`. `None` when the worker
/// has never had one.
pub async fn get_checklist(
    store: &Store,
    actor: &Actor,
    worker_id: Uuid,
) -> Result<Option<Checklist>> {
    if !actor.is_self(worker_id) {
        actor.require(Permission::OnboardingRead)?;
    }
    let org = actor.organization_id;
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    let latest: Option<(Uuid,)> = sqlx::query_as(
        "SELECT id FROM onboarding_checklists WHERE organization_id = ? AND worker_id = ?
         ORDER BY created_at DESC, id DESC LIMIT 1",
    )
    .bind(org)
    .bind(worker_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)?;
    match latest {
        None => Ok(None),
        Some((id,)) => Ok(Some(fetch_checklist(&mut conn, org, id).await?)),
    }
}

/// Open checklists for the admin list, oldest start date first. `OnboardingRead`.
pub async fn list_open(store: &Store, actor: &Actor) -> Result<Vec<ChecklistSummary>> {
    actor.require(Permission::OnboardingRead)?;
    let org = actor.organization_id;
    let today = Utc::now().date_naive();
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    let heads: Vec<(Uuid, Uuid, NaiveDate, String, String, Option<String>)> = sqlx::query_as(
        "SELECT c.id, c.worker_id, c.start_date, w.legal_first_name, w.legal_last_name, w.preferred_name
         FROM onboarding_checklists c
         JOIN workers w ON w.id = c.worker_id AND w.organization_id = c.organization_id
         WHERE c.organization_id = ? AND c.status = 'open'
         ORDER BY c.start_date, c.created_at, c.id",
    )
    .bind(org)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;
    let tasks: Vec<(Uuid, String, bool, Option<NaiveDate>)> = sqlx::query_as(
        "SELECT t.checklist_id, t.status, t.required, t.due_date
         FROM onboarding_tasks t JOIN onboarding_checklists c ON c.id = t.checklist_id
         WHERE t.organization_id = ? AND c.status = 'open'",
    )
    .bind(org)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;
    let mut counts: HashMap<Uuid, (i64, i64, i64)> = HashMap::new();
    for (checklist_id, status, required, due) in tasks {
        let entry = counts.entry(checklist_id).or_insert((0, 0, 0));
        entry.1 += 1;
        if status != "open" {
            entry.0 += 1;
        } else if required && due.is_some_and(|d| d < today) {
            entry.2 += 1;
        }
    }
    Ok(heads
        .into_iter()
        .map(|(id, worker_id, start, first, last, preferred)| {
            let (done, total, overdue) = counts.get(&id).copied().unwrap_or((0, 0, 0));
            ChecklistSummary {
                checklist_id: id,
                worker_id,
                worker_name: match preferred {
                    Some(p) => p,
                    None => format!("{first} {last}"),
                },
                start_date: start,
                status: ChecklistStatus::Open,
                done,
                total,
                overdue,
            }
        })
        .collect())
}

/// Decrypted form answers for a task. The worker themself (a person), or a person with
/// `OnboardingManage`. The i9_section1 answers also need `ConfidentialAccess` unless it is the worker.
/// Audited without values.
pub async fn get_task_answers(
    store: &Store,
    actor: &Actor,
    task_id: Uuid,
) -> Result<Map<String, Value>> {
    let org = actor.organization_id;
    let mut tx = store.begin().await?;
    let task = fetch_task(&mut tx, org, task_id).await?;
    let self_access = actor.is_self(task.worker_id) && actor.is_human();
    if !self_access {
        if !actor.is_human() {
            return Err(Error::Forbidden(
                "onboarding answers are visible to people only".into(),
            ));
        }
        actor.require(Permission::OnboardingManage)?;
    }
    if task.form_key.as_deref() == Some("i9_section1") && !self_access {
        actor.require(Permission::ConfidentialAccess)?;
    }
    let data: Option<(Option<Vec<u8>>,)> = sqlx::query_as(
        "SELECT data_enc FROM onboarding_tasks WHERE organization_id = ? AND id = ?",
    )
    .bind(org)
    .bind(task_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_err)?;
    let answers = match data.and_then(|(enc,)| enc) {
        Some(bytes) => {
            let json = store.crypto.decrypt_str(&bytes)?;
            serde_json::from_str::<Map<String, Value>>(&json).map_err(Error::internal)?
        }
        None => Map::new(),
    };
    audit::record(
        &mut tx,
        actor,
        "view_answers",
        TASK,
        task_id,
        None::<&()>,
        None::<&()>,
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(answers)
}

// ---------- overdue reminders ----------

/// Sends one reminder per worker per day for overdue required worker tasks. System job (no actor
/// check); the caller is the scheduler. Returns how many workers were reminded. A worker with a
/// user account gets an in-app notification; a worker without one gets an email when they have an
/// address on file.
pub async fn send_overdue_reminders(
    store: &Store,
    organization_id: Uuid,
    today: NaiveDate,
) -> Result<usize> {
    let actor = Actor::system(organization_id);
    let day_start = DateTime::<Utc>::from_naive_utc_and_offset(
        today
            .and_hms_opt(0, 0, 0)
            .ok_or_else(|| bad_value("date"))?,
        Utc,
    );
    let title = "Onboarding tasks are overdue";
    let body = "You have overdue onboarding tasks. Sign in to finish them.";

    enum Target {
        User(Uuid),
        Email(String),
    }
    let mut targets: Vec<(Uuid, Target)> = Vec::new();
    {
        let mut conn = store.pool.acquire().await.map_err(db_err)?;
        let rows = sqlx::query_as::<_, OverdueRow>(
            "SELECT DISTINCT t.worker_id AS worker_id, w.email AS email, u.id AS user_id
             FROM onboarding_tasks t
             JOIN onboarding_checklists c ON c.id = t.checklist_id
             JOIN workers w ON w.id = t.worker_id AND w.organization_id = t.organization_id
             LEFT JOIN users u ON u.worker_id = t.worker_id AND u.organization_id = t.organization_id AND u.active = 1
             WHERE t.organization_id = ? AND c.status = 'open' AND t.status = 'open' AND t.required = 1
               AND t.assignee = 'worker' AND t.due_date IS NOT NULL AND t.due_date < ?
             ORDER BY t.worker_id",
        )
        .bind(organization_id)
        .bind(today)
        .fetch_all(&mut *conn)
        .await
        .map_err(db_err)?;
        let mut seen = std::collections::HashSet::new();
        for row in rows {
            if !seen.insert(row.worker_id) {
                continue;
            }
            if let Some(user_id) = row.user_id {
                let (sent,): (i64,) = sqlx::query_as(
                    "SELECT COUNT(*) FROM notifications WHERE organization_id = ? AND user_id = ? AND kind = ? AND created_at >= ?",
                )
                .bind(organization_id)
                .bind(user_id)
                .bind(OVERDUE_KIND)
                .bind(day_start)
                .fetch_one(&mut *conn)
                .await
                .map_err(db_err)?;
                if sent == 0 {
                    targets.push((row.worker_id, Target::User(user_id)));
                }
            } else if let Some(email) = row.email.filter(|e| !e.trim().is_empty()) {
                let (sent,): (i64,) = sqlx::query_as(
                    "SELECT COUNT(*) FROM email_outbox WHERE organization_id = ? AND to_address = ? AND subject = ? AND created_at >= ?",
                )
                .bind(organization_id)
                .bind(&email)
                .bind(title)
                .bind(day_start)
                .fetch_one(&mut *conn)
                .await
                .map_err(db_err)?;
                if sent == 0 {
                    targets.push((row.worker_id, Target::Email(email)));
                }
            }
        }
    }

    let mut reminded = 0;
    for (worker_id, target) in targets {
        let mut tx = store.begin().await?;
        let (user_id, email_to) = match target {
            Target::User(u) => (Some(u), None),
            Target::Email(e) => (None, Some(e)),
        };
        notify(
            &mut tx,
            NewNotification {
                organization_id,
                user_id,
                email_to,
                kind: OVERDUE_KIND.into(),
                title: title.into(),
                body: body.into(),
                link: Some("/me/onboarding".into()),
            },
        )
        .await?;
        audit::record(
            &mut tx,
            &actor,
            "send_reminder",
            WORKER,
            worker_id,
            None::<&()>,
            None::<&()>,
        )
        .await?;
        tx.commit().await.map_err(db_err)?;
        reminded += 1;
    }
    Ok(reminded)
}

// ---------- new-hire report ----------

/// The state-agency new-hire report as CSV. `OnboardingManage` and `SensitiveRead` (a person).
/// Covers employees whose start date falls in `from..=to` and whose home state is `state`.
/// The SSN and date of birth are read through the sensitive store, so each read is audited.
pub async fn new_hire_report_csv(
    store: &Store,
    actor: &Actor,
    state: &str,
    from: NaiveDate,
    to: NaiveDate,
) -> Result<String> {
    actor.require(Permission::OnboardingManage)?;
    actor.require(Permission::SensitiveRead)?;
    if !is_us_state(state) {
        return Err(Error::Validation(vec![FieldError::new(
            "state",
            "must be a two-letter US state code",
        )]));
    }
    if from > to {
        return Err(Error::Validation(vec![FieldError::new(
            "to",
            "must be on or after from",
        )]));
    }
    let org = actor.organization_id;
    let rows: Vec<ReportRow> = {
        let mut conn = store.pool.acquire().await.map_err(db_err)?;
        sqlx::query_as::<_, ReportRow>(
            "SELECT w.id AS id, w.legal_first_name AS legal_first_name, w.legal_last_name AS legal_last_name,
                    w.start_date AS start_date, w.address_line1 AS address_line1, w.address_line2 AS address_line2,
                    w.address_city AS address_city, w.address_state AS address_state,
                    w.address_postal_code AS address_postal_code, l.address_state AS loc_state,
                    e.name AS emp_name, e.ein AS emp_ein, e.address_line1 AS emp_line1, e.address_line2 AS emp_line2,
                    e.address_city AS emp_city, e.address_state AS emp_state, e.address_postal_code AS emp_postal_code
             FROM workers w
             JOIN legal_employers e ON e.id = w.legal_employer_id AND e.organization_id = w.organization_id
             LEFT JOIN work_locations l ON l.id = w.home_location_id AND l.organization_id = w.organization_id
             WHERE w.organization_id = ? AND w.worker_type = 'employee' AND w.start_date IS NOT NULL
               AND w.start_date >= ? AND w.start_date <= ?
             ORDER BY w.start_date, w.legal_last_name, w.legal_first_name, w.id",
        )
        .bind(org)
        .bind(from)
        .bind(to)
        .fetch_all(&mut *conn)
        .await
        .map_err(db_err)?
    };

    let mut out = String::from(
        "employee_first_name,employee_last_name,ssn,address_line1,city,state,postal_code,date_of_birth,hire_date,employer_name,employer_ein,employer_address\n",
    );
    for row in rows {
        let home = row
            .loc_state
            .clone()
            .unwrap_or_else(|| row.emp_state.clone());
        if !home.eq_ignore_ascii_case(state) {
            continue;
        }
        let sensitive = workers::get_sensitive(store, actor, row.id).await?;
        let ssn = if matches!(sensitive.tin_type, Some(TinType::Ssn)) {
            sensitive.tin.clone().unwrap_or_default()
        } else {
            String::new()
        };
        let dob = sensitive
            .date_of_birth
            .map(|d| d.to_string())
            .unwrap_or_default();
        let line1 = join_nonempty(&[row.address_line1.as_deref(), row.address_line2.as_deref()]);
        let employer_address = format!(
            "{}, {}, {} {}",
            join_nonempty(&[Some(row.emp_line1.as_str()), row.emp_line2.as_deref()]),
            row.emp_city,
            row.emp_state,
            row.emp_postal_code
        );
        let fields = [
            row.legal_first_name,
            row.legal_last_name,
            ssn,
            line1,
            row.address_city.unwrap_or_default(),
            row.address_state.unwrap_or_default(),
            row.address_postal_code.unwrap_or_default(),
            dob,
            row.start_date.to_string(),
            row.emp_name,
            row.emp_ein.unwrap_or_default(),
            employer_address,
        ];
        let line: Vec<String> = fields.iter().map(|f| csv_field(f)).collect();
        out.push_str(&line.join(","));
        out.push('\n');
    }
    Ok(out)
}

fn join_nonempty(parts: &[Option<&str>]) -> String {
    parts
        .iter()
        .flatten()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(", ")
}

/// One CSV field: quoted when it holds a comma, quote or line break.
fn csv_field(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{actor_with, setup};
    use crate::users::{NewUser, authenticate, create_token, create_user};
    use hrms_core::auth::{AccessRole, ActorType};
    use hrms_core::workers::{NewWorker, SensitivePatch};
    use serde_json::json;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    /// An employer and a work location in `state`. Returns (employer_id, location_id).
    async fn employer_in(store: &Store, actor: &Actor, state: &str) -> (Uuid, Uuid) {
        let employer_id = new_id();
        let address =
            json!({"line1": "1 Main St", "city": "Town", "state": state, "postal_code": "32801"});
        let e = crate::organization::create_legal_employer(
            store,
            actor,
            serde_json::from_value(json!({
                "name": format!("Studio {}", employer_id), "ein": format!("12-{:07}", new_id().as_u128() % 10_000_000), "address": address
            }))
            .unwrap(),
        )
        .await
        .unwrap();
        let l = crate::organization::create_work_location(
            store,
            actor,
            serde_json::from_value(json!({
                "legal_employer_id": e.id, "name": format!("HQ {}", e.id), "address": address,
                "time_zone": "America/New_York"
            }))
            .unwrap(),
        )
        .await
        .unwrap();
        (e.id, l.id)
    }

    async fn worker_of(
        store: &Store,
        actor: &Actor,
        employer: Uuid,
        location: Option<Uuid>,
        kind: &str,
        start: Option<NaiveDate>,
    ) -> Uuid {
        let input: NewWorker = serde_json::from_value(json!({
            "legal_first_name": "Ana",
            "legal_last_name": format!("Diaz{}", new_id()),
            "email": format!("{}@test.dev", new_id()),
            "worker_type": kind,
            "flsa_status": if kind == "employee" { Some("non_exempt") } else { None },
            "contractor_entity": if kind == "contractor" { Some("individual") } else { None },
            "legal_employer_id": employer,
            "home_location_id": location,
            "start_date": start,
            "address": {"line1": "9 Oak", "city": "Town", "state": "FL", "postal_code": "32801"}
        }))
        .unwrap();
        workers::create_worker(store, actor, input)
            .await
            .unwrap()
            .id
    }

    async fn set_status(store: &Store, worker: Uuid, status: &str) {
        sqlx::query("UPDATE workers SET status = ? WHERE id = ?")
            .bind(status)
            .bind(worker)
            .execute(&store.pool)
            .await
            .unwrap();
    }

    fn keys(c: &Checklist) -> Vec<&str> {
        c.tasks.iter().map(|t| t.key.as_str()).collect()
    }

    fn task<'a>(c: &'a Checklist, key: &str) -> &'a Task {
        c.tasks.iter().find(|t| t.key == key).unwrap()
    }

    /// A signed-in user linked to a worker, with the given roles.
    async fn worker_actor(store: &Store, owner: &Actor, worker: Uuid) -> Actor {
        let u = create_user(
            store,
            owner,
            NewUser {
                email: format!("{}@test.dev", new_id()),
                display_name: "Worker".into(),
                password: None,
                roles: vec![AccessRole::Employee],
                worker_id: Some(worker),
            },
        )
        .await
        .unwrap();
        let t = create_token(store, owner, u.id, "test", ActorType::User)
            .await
            .unwrap();
        authenticate(store, &t).await.unwrap()
    }

    #[tokio::test]
    async fn florida_employee_gets_federal_and_state_tasks_with_due_dates() {
        let (store, owner) = setup().await;
        let (e, l) = employer_in(&store, &owner, "FL").await;
        let w = worker_of(&store, &owner, e, Some(l), "employee", None).await;
        let c = generate_checklist(&store, &owner, w, d(2026, 5, 4))
            .await
            .unwrap();
        assert_eq!(c.state, "FL");
        for k in [
            "w4",
            "i9_section1",
            "i9_section2",
            "new_hire_report",
            "personal_info",
        ] {
            assert!(keys(&c).contains(&k), "missing {k}: {:?}", keys(&c));
        }
        assert!(!keys(&c).contains(&"g4"));
        // Start Monday 2026-05-04: I-9 section 2 is the third business day after.
        assert_eq!(task(&c, "i9_section2").due_date, Some(d(2026, 5, 7)));
        assert_eq!(task(&c, "new_hire_report").due_date, Some(d(2026, 5, 24)));
        assert_eq!(task(&c, "personal_info").due_date, Some(d(2026, 5, 3)));
        assert_eq!(task(&c, "i9_section2").assignee, Assignee::Employer);
        assert_eq!(
            task(&c, "i9_section2").form_key.as_deref(),
            Some("i9_section2")
        );
    }

    #[tokio::test]
    async fn georgia_employee_gets_g4_and_ten_day_report_and_everify_at_eleven() {
        let (store, owner) = setup().await;
        let (e, l) = employer_in(&store, &owner, "GA").await;
        let w = worker_of(&store, &owner, e, Some(l), "employee", None).await;
        let c = generate_checklist(&store, &owner, w, d(2026, 5, 4))
            .await
            .unwrap();
        assert!(keys(&c).contains(&"g4"));
        assert_eq!(task(&c, "new_hire_report").due_date, Some(d(2026, 5, 14)));
        assert!(
            !keys(&c).contains(&"everify"),
            "no active employees is below 11"
        );

        // Eleven active employees (the candidate above does not count).
        for _ in 0..11 {
            let other = worker_of(&store, &owner, e, Some(l), "employee", None).await;
            set_status(&store, other, "active").await;
        }
        let w2 = worker_of(&store, &owner, e, Some(l), "employee", None).await;
        let c2 = generate_checklist(&store, &owner, w2, d(2026, 5, 4))
            .await
            .unwrap();
        assert!(keys(&c2).contains(&"everify"));
    }

    #[tokio::test]
    async fn contractor_gets_w9_and_no_i9() {
        let (store, owner) = setup().await;
        let (e, l) = employer_in(&store, &owner, "FL").await;
        let w = worker_of(&store, &owner, e, Some(l), "contractor", None).await;
        let c = generate_checklist(&store, &owner, w, d(2026, 5, 4))
            .await
            .unwrap();
        assert!(keys(&c).contains(&"w9"));
        assert!(!keys(&c).iter().any(|k| k.starts_with("i9")));
        assert!(keys(&c).contains(&"certificate_of_insurance"));
    }

    #[tokio::test]
    async fn required_policy_adds_an_acknowledgement_task() {
        let (store, owner) = setup().await;
        let (e, l) = employer_in(&store, &owner, "FL").await;
        let pid = new_id();
        sqlx::query(
            "INSERT INTO policies (id, organization_id, title, body, version, status, worker_types,
             required_at_onboarding, requires_signature, published_at, created_by, created_at, updated_at)
             VALUES (?, ?, 'Harassment policy', 'text', 1, 'published', '[\"employee\"]', 1, 0, ?, ?, ?, ?)",
        )
        .bind(pid)
        .bind(owner.organization_id)
        .bind(now())
        .bind(owner.user_id)
        .bind(now())
        .bind(now())
        .execute(&store.pool)
        .await
        .unwrap();
        let w = worker_of(&store, &owner, e, Some(l), "employee", None).await;
        let c = generate_checklist(&store, &owner, w, d(2026, 5, 4))
            .await
            .unwrap();
        let ack = task(&c, &format!("policy:{pid}"));
        assert_eq!(ack.kind, TaskKind::Acknowledgement);
        assert_eq!(ack.policy_id, Some(pid));
        assert_eq!(ack.assignee, Assignee::Worker);
        assert_eq!(ack.due_date, Some(d(2026, 5, 4)));
    }

    #[tokio::test]
    async fn second_open_checklist_is_a_conflict_and_permissions_hold() {
        let (store, owner) = setup().await;
        let (e, l) = employer_in(&store, &owner, "FL").await;
        let w = worker_of(&store, &owner, e, Some(l), "employee", None).await;
        let manager = actor_with(&store, &owner, &[AccessRole::Manager]).await;
        assert!(matches!(
            generate_checklist(&store, &manager, w, d(2026, 5, 4)).await,
            Err(Error::Forbidden(_))
        ));
        generate_checklist(&store, &owner, w, d(2026, 5, 4))
            .await
            .unwrap();
        assert!(matches!(
            generate_checklist(&store, &owner, w, d(2026, 5, 4)).await,
            Err(Error::Conflict(_))
        ));
        assert!(get_checklist(&store, &manager, w).await.unwrap().is_some());
    }

    #[tokio::test]
    async fn other_organizations_cannot_see_checklists() {
        let (store, owner) = setup().await;
        let (e, l) = employer_in(&store, &owner, "FL").await;
        let w = worker_of(&store, &owner, e, Some(l), "employee", None).await;
        generate_checklist(&store, &owner, w, d(2026, 5, 4))
            .await
            .unwrap();
        let other = Actor {
            organization_id: new_id(),
            ..owner.clone()
        };
        assert!(get_checklist(&store, &other, w).await.unwrap().is_none());
        assert!(list_open(&store, &other).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn worker_completes_w4_with_attestation_and_missing_attest_fails() {
        let (store, owner) = setup().await;
        let (e, l) = employer_in(&store, &owner, "FL").await;
        let w = worker_of(&store, &owner, e, Some(l), "employee", None).await;
        let c = generate_checklist(&store, &owner, w, d(2026, 5, 4))
            .await
            .unwrap();
        let w4 = task(&c, "w4").id;
        let me = worker_actor(&store, &owner, w).await;
        let answers = json!({
            "filing_status": "single", "multiple_jobs": false, "dependents_amount": 0,
            "other_income": 0, "deductions": 0, "extra_withholding": 0, "exempt": false
        });
        let no_attest = CompleteTask {
            answers: answers.as_object().cloned(),
            ..Default::default()
        };
        assert!(matches!(
            complete_task(&store, &me, w4, no_attest).await,
            Err(Error::Validation(_))
        ));
        let done = complete_task(
            &store,
            &me,
            w4,
            CompleteTask {
                answers: answers.as_object().cloned(),
                attest: Some(true),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(done.status, TaskStatus::Done);
        assert_eq!(done.completed_by, Some(me.user_id));
        let stored = get_task_answers(&store, &me, w4).await.unwrap();
        assert_eq!(stored["filing_status"], "single");
    }

    #[tokio::test]
    async fn worker_cannot_complete_employer_task() {
        let (store, owner) = setup().await;
        let (e, l) = employer_in(&store, &owner, "FL").await;
        let w = worker_of(&store, &owner, e, Some(l), "employee", None).await;
        let c = generate_checklist(&store, &owner, w, d(2026, 5, 4))
            .await
            .unwrap();
        let me = worker_actor(&store, &owner, w).await;
        let result = complete_task(
            &store,
            &me,
            task(&c, "i9_section2").id,
            CompleteTask {
                answers: json!({
                    "document_title": "Passport", "issuing_authority": "US", "document_number": "1",
                    "first_day_of_employment": "2026-05-04", "reviewer_name": "Owner"
                })
                .as_object()
                .cloned(),
                ..Default::default()
            },
        )
        .await;
        assert!(matches!(result, Err(Error::Forbidden(_))));
    }

    #[tokio::test]
    async fn direct_deposit_writes_bank_details_and_answers_are_encrypted() {
        let (store, owner) = setup().await;
        let (e, l) = employer_in(&store, &owner, "FL").await;
        let w = worker_of(&store, &owner, e, Some(l), "employee", None).await;
        let c = generate_checklist(&store, &owner, w, d(2026, 5, 4))
            .await
            .unwrap();
        let dd = task(&c, "direct_deposit").id;
        let me = worker_actor(&store, &owner, w).await;
        complete_task(
            &store,
            &me,
            dd,
            CompleteTask {
                answers: json!({
                    "bank_routing": "021000021", "bank_account": "12345678", "account_type": "checking"
                })
                .as_object()
                .cloned(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let sensitive = workers::get_sensitive(&store, &owner, w).await.unwrap();
        assert_eq!(sensitive.bank_routing.as_deref(), Some("021000021"));
        assert_eq!(sensitive.bank_account.as_deref(), Some("12345678"));

        let (raw,): (Vec<u8>,) =
            sqlx::query_as("SELECT data_enc FROM onboarding_tasks WHERE id = ?")
                .bind(dd)
                .fetch_one(&store.pool)
                .await
                .unwrap();
        assert!(
            serde_json::from_slice::<Value>(&raw).is_err(),
            "answers must not be plain JSON"
        );
    }

    #[tokio::test]
    async fn personal_info_updates_the_worker_profile() {
        let (store, owner) = setup().await;
        let (e, l) = employer_in(&store, &owner, "FL").await;
        let w = worker_of(&store, &owner, e, Some(l), "employee", None).await;
        let c = generate_checklist(&store, &owner, w, d(2026, 5, 4))
            .await
            .unwrap();
        let me = worker_actor(&store, &owner, w).await;
        complete_task(
            &store,
            &me,
            task(&c, "personal_info").id,
            CompleteTask {
                answers: json!({
                    "legal_first_name": "Ana", "legal_last_name": "Lopez", "preferred_name": "Annie",
                    "phone": "555-0100", "address_line1": "2 Pine", "city": "Orlando",
                    "state": "FL", "postal_code": "32801"
                })
                .as_object()
                .cloned(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let profile = workers::get_worker(&store, &owner, w).await.unwrap();
        assert_eq!(profile.legal_last_name, "Lopez");
        assert_eq!(profile.preferred_name.as_deref(), Some("Annie"));
        assert_eq!(profile.phone.as_deref(), Some("555-0100"));
    }

    #[tokio::test]
    async fn answers_are_visible_to_the_worker_and_managers_only() {
        let (store, owner) = setup().await;
        let (e, l) = employer_in(&store, &owner, "FL").await;
        let w = worker_of(&store, &owner, e, Some(l), "employee", None).await;
        let c = generate_checklist(&store, &owner, w, d(2026, 5, 4))
            .await
            .unwrap();
        let emergency = task(&c, "emergency_contact").id;
        let me = worker_actor(&store, &owner, w).await;
        complete_task(
            &store,
            &me,
            emergency,
            CompleteTask {
                answers: json!({"name": "Sam", "relationship": "Brother", "phone": "555"})
                    .as_object()
                    .cloned(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let other_worker = worker_of(&store, &owner, e, Some(l), "employee", None).await;
        let stranger = worker_actor(&store, &owner, other_worker).await;
        assert!(matches!(
            get_task_answers(&store, &stranger, emergency).await,
            Err(Error::Forbidden(_))
        ));
        let hr = actor_with(&store, &owner, &[AccessRole::HrAdmin]).await;
        assert_eq!(
            get_task_answers(&store, &hr, emergency).await.unwrap()["name"],
            "Sam"
        );
    }

    #[tokio::test]
    async fn waive_needs_a_note_and_completing_all_tasks_completes_the_checklist() {
        let (store, owner) = setup().await;
        let (e, l) = employer_in(&store, &owner, "FL").await;
        let w = worker_of(&store, &owner, e, Some(l), "employee", None).await;
        let c = generate_checklist(&store, &owner, w, d(2026, 5, 4))
            .await
            .unwrap();
        let first = task(&c, "w4").id;
        assert!(matches!(
            waive_task(&store, &owner, first, "  ".into()).await,
            Err(Error::Validation(_))
        ));
        let waived = waive_task(&store, &owner, first, "Covered by prior filing".into())
            .await
            .unwrap();
        assert_eq!(waived.status, TaskStatus::Waived);

        // Waive every other required task; the last one closes the checklist.
        let required: Vec<Uuid> = c
            .tasks
            .iter()
            .filter(|t| t.required && t.id != first)
            .map(|t| t.id)
            .collect();
        for id in required {
            waive_task(&store, &owner, id, "Not applicable".into())
                .await
                .unwrap();
        }
        let after = get_checklist(&store, &owner, w).await.unwrap().unwrap();
        assert_eq!(after.status, ChecklistStatus::Complete);
        assert!(after.completed_at.is_some());
        let (notes,): (i64,) = sqlx::query_as(
            "SELECT COUNT(*) FROM notifications WHERE user_id = ? AND kind = 'onboarding_complete'",
        )
        .bind(owner.user_id)
        .fetch_one(&store.pool)
        .await
        .unwrap();
        assert_eq!(notes, 1);
    }

    #[tokio::test]
    async fn upload_task_needs_a_document_for_this_worker() {
        let (store, owner) = setup().await;
        let (e, l) = employer_in(&store, &owner, "FL").await;
        let contractor = worker_of(&store, &owner, e, Some(l), "contractor", None).await;
        let c = generate_checklist(&store, &owner, contractor, d(2026, 5, 4))
            .await
            .unwrap();
        let coi = task(&c, "certificate_of_insurance").id;
        let me = worker_actor(&store, &owner, contractor).await;
        assert!(matches!(
            complete_task(&store, &me, coi, CompleteTask::default()).await,
            Err(Error::Validation(_))
        ));
        let mut tx = store.begin().await.unwrap();
        let doc = crate::documents::store_document_in_tx(
            &store,
            &mut tx,
            &owner,
            Some(contractor),
            hrms_core::documents::DocumentCategory::CertificateOfInsurance,
            "COI",
            "coi.pdf",
            "application/pdf",
            b"%PDF-1.4 test",
            None,
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        let done = complete_task(
            &store,
            &me,
            coi,
            CompleteTask {
                document_id: Some(doc.id),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(done.document_id, Some(doc.id));
        assert_eq!(done.status, TaskStatus::Done);
    }

    #[tokio::test]
    async fn custom_task_and_reminders() {
        let (store, owner) = setup().await;
        let (e, l) = employer_in(&store, &owner, "FL").await;
        let w = worker_of(&store, &owner, e, Some(l), "employee", None).await;
        let c = generate_checklist(&store, &owner, w, d(2026, 5, 4))
            .await
            .unwrap();
        let manager = actor_with(&store, &owner, &[AccessRole::Manager]).await;
        assert!(matches!(
            add_task(
                &store,
                &manager,
                c.id,
                "Laptop".into(),
                Assignee::Employer,
                None,
                true
            )
            .await,
            Err(Error::Forbidden(_))
        ));
        let t = add_task(
            &store,
            &owner,
            c.id,
            "Laptop handover".into(),
            Assignee::Employer,
            Some(d(2026, 5, 5)),
            true,
        )
        .await
        .unwrap();
        assert_eq!(t.kind, TaskKind::Custom);
        assert_eq!(t.position as usize, c.tasks.len());

        // Overdue on 2026-05-10: the worker's own tasks are past due. The worker has an account,
        // so one in-app reminder goes out, and a second run the same day sends nothing.
        let account = create_user(
            &store,
            &owner,
            NewUser {
                email: format!("{}@test.dev", new_id()),
                display_name: "Worker".into(),
                password: None,
                roles: vec![AccessRole::Employee],
                worker_id: Some(w),
            },
        )
        .await
        .unwrap();
        assert_eq!(
            send_overdue_reminders(&store, owner.organization_id, d(2026, 5, 10))
                .await
                .unwrap(),
            1
        );
        assert_eq!(
            send_overdue_reminders(&store, owner.organization_id, d(2026, 5, 10))
                .await
                .unwrap(),
            0
        );
        let (n,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM notifications WHERE user_id = ?")
            .bind(account.id)
            .fetch_one(&store.pool)
            .await
            .unwrap();
        assert_eq!(n, 1);
    }

    #[tokio::test]
    async fn florida_new_hire_report_csv() {
        let (store, owner) = setup().await;
        let (e, l) = employer_in(&store, &owner, "FL").await;
        let w = worker_of(&store, &owner, e, Some(l), "employee", Some(d(2026, 5, 4))).await;
        workers::set_sensitive(
            &store,
            &owner,
            w,
            SensitivePatch {
                tin: Some(Some("123-45-6789".into())),
                tin_type: Some(Some(TinType::Ssn)),
                date_of_birth: Some(Some(d(1990, 2, 28))),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        // Outside the range and in another state: left out.
        worker_of(&store, &owner, e, Some(l), "employee", Some(d(2026, 7, 1))).await;
        let (ga_e, ga_l) = employer_in(&store, &owner, "GA").await;
        worker_of(
            &store,
            &owner,
            ga_e,
            Some(ga_l),
            "employee",
            Some(d(2026, 5, 5)),
        )
        .await;

        let csv = new_hire_report_csv(&store, &owner, "FL", d(2026, 5, 1), d(2026, 5, 31))
            .await
            .unwrap();
        let lines: Vec<&str> = csv.lines().collect();
        assert_eq!(
            lines[0],
            "employee_first_name,employee_last_name,ssn,address_line1,city,state,postal_code,date_of_birth,hire_date,employer_name,employer_ein,employer_address"
        );
        assert_eq!(lines.len(), 2, "{csv}");
        assert!(lines[1].contains(",123-45-6789,"));
        assert!(lines[1].contains(",1990-02-28,2026-05-04,"));
        assert!(
            lines[1].ends_with("\"1 Main St, Town, FL 32801\""),
            "{}",
            lines[1]
        );

        let manager = actor_with(&store, &owner, &[AccessRole::Manager]).await;
        assert!(matches!(
            new_hire_report_csv(&store, &manager, "FL", d(2026, 5, 1), d(2026, 5, 31)).await,
            Err(Error::Forbidden(_))
        ));
        assert!(matches!(
            new_hire_report_csv(&store, &owner, "FL", d(2026, 6, 1), d(2026, 5, 1)).await,
            Err(Error::Validation(_))
        ));
    }

    #[test]
    fn csv_quotes_only_when_needed() {
        assert_eq!(csv_field("plain"), "plain");
        assert_eq!(csv_field("a, b"), "\"a, b\"");
        assert_eq!(csv_field("say \"hi\""), "\"say \"\"hi\"\"\"");
    }
}
