//! HR cases (WP-503, CASE-1..3): case files, parties, assignees and the append-only entry log.
//!
//! Access: every function needs `CasesAccess` (human only). Visibility is `hrms_core::cases::case_visible`:
//! HR sees all cases, an investigator sees the cases they are assigned to, and a subject never sees
//! the case (reported as NotFound). Every successful read of a case or its entries writes a `view`
//! audit row in the same transaction. Nothing is emitted to webhooks: cases are confidential.
//!
//! Each function opens one transaction and never calls another service while holding it.
use chrono::{DateTime, Datelike, NaiveDate, Utc};
use hrms_core::auth::{Actor, Permission};
use hrms_core::cases::*;
use hrms_core::ids::new_id;
use hrms_core::notifications::NewNotification;
use hrms_core::{Error, FieldError, Result};
use sqlx::sqlite::SqliteConnection;
use uuid::Uuid;

use crate::Store;
use crate::audit;
use crate::db::{Tx, db_err, now};
use crate::notifications::notify;

const CASE: &str = "case";
const PARTY: &str = "case_party";
const ENTRY: &str = "case_entry";

fn field(name: &str, message: &str) -> Error {
    Error::Validation(vec![FieldError::new(name, message)])
}

fn corrupt(what: &str) -> Error {
    Error::Internal(format!("corrupt {what} in database"))
}

fn dedupe(mut ids: Vec<Uuid>) -> Vec<Uuid> {
    ids.sort();
    ids.dedup();
    ids
}

// ---------- row mapping ----------

#[derive(sqlx::FromRow)]
struct CaseRow {
    id: Uuid,
    organization_id: Uuid,
    number: String,
    case_type: String,
    status: String,
    title: String,
    summary: String,
    intake_by: Uuid,
    intake_channel: String,
    opened_on: NaiveDate,
    outcome: Option<String>,
    closed_on: Option<NaiveDate>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

const CASE_COLS: &str = "id, organization_id, number, case_type, status, title, summary, intake_by, intake_channel, opened_on, outcome, closed_on, created_at, updated_at";

fn case_from_row(r: CaseRow, assigned_user_ids: Vec<Uuid>) -> Result<Case> {
    Ok(Case {
        case_type: CaseType::parse(&r.case_type).ok_or_else(|| corrupt("case type"))?,
        status: CaseStatus::parse(&r.status).ok_or_else(|| corrupt("case status"))?,
        id: r.id,
        organization_id: r.organization_id,
        number: r.number,
        title: r.title,
        summary: r.summary,
        intake_by: r.intake_by,
        intake_channel: r.intake_channel,
        opened_on: r.opened_on,
        assigned_user_ids,
        outcome: r.outcome,
        closed_on: r.closed_on,
        created_at: r.created_at,
        updated_at: r.updated_at,
    })
}

#[derive(sqlx::FromRow)]
struct PartyRow {
    case_id: Uuid,
    worker_id: Option<Uuid>,
    name: Option<String>,
    role: String,
}

#[derive(sqlx::FromRow)]
struct EntryRow {
    id: Uuid,
    case_id: Uuid,
    author_user_id: Uuid,
    kind: String,
    body: String,
    document_id: Option<Uuid>,
    at: DateTime<Utc>,
}

const ENTRY_COLS: &str = "id, case_id, author_user_id, kind, body, document_id, at";

// ---------- loading (connection-level, used inside a transaction) ----------

async fn assignees(conn: &mut SqliteConnection, org: Uuid, case_id: Uuid) -> Result<Vec<Uuid>> {
    let rows: Vec<(Uuid,)> = sqlx::query_as(
        "SELECT user_id FROM case_assignees WHERE organization_id = ? AND case_id = ? ORDER BY user_id",
    )
    .bind(org)
    .bind(case_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;
    Ok(rows.into_iter().map(|(u,)| u).collect())
}

async fn load_parties(
    conn: &mut SqliteConnection,
    org: Uuid,
    case_id: Uuid,
) -> Result<Vec<CaseParty>> {
    let rows = sqlx::query_as::<_, PartyRow>(
        "SELECT case_id, worker_id, name, role FROM case_parties
         WHERE organization_id = ? AND case_id = ? ORDER BY created_at, id",
    )
    .bind(org)
    .bind(case_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;
    rows.into_iter()
        .map(|r| {
            Ok(CaseParty {
                case_id: r.case_id,
                worker_id: r.worker_id,
                name: r.name,
                role: PartyRole::parse(&r.role).ok_or_else(|| corrupt("party role"))?,
            })
        })
        .collect()
}

/// Worker ids of the case's subjects.
fn subject_workers(parties: &[CaseParty]) -> Vec<Uuid> {
    parties
        .iter()
        .filter(|p| p.role == PartyRole::Subject)
        .filter_map(|p| p.worker_id)
        .collect()
}

async fn load_entries(
    conn: &mut SqliteConnection,
    org: Uuid,
    case_id: Uuid,
) -> Result<Vec<CaseEntry>> {
    let rows = sqlx::query_as::<_, EntryRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {ENTRY_COLS} FROM case_entries WHERE organization_id = ? AND case_id = ? ORDER BY at, id"
    )))
    .bind(org)
    .bind(case_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;
    Ok(rows
        .into_iter()
        .map(|r| CaseEntry {
            id: r.id,
            case_id: r.case_id,
            author_user_id: r.author_user_id,
            kind: r.kind,
            body: r.body,
            document_id: r.document_id,
            at: r.at,
        })
        .collect())
}

/// Loads a case with its assignees and parties. Does not check visibility.
async fn hydrate(
    conn: &mut SqliteConnection,
    org: Uuid,
    row: CaseRow,
) -> Result<(Case, Vec<CaseParty>)> {
    let id = row.id;
    let assigned = assignees(conn, org, id).await?;
    let parties = load_parties(conn, org, id).await?;
    Ok((case_from_row(row, assigned)?, parties))
}

/// Loads a case the actor may see. A case that does not exist and a case the actor may not see
/// both come back as NotFound.
async fn load_visible(
    conn: &mut SqliteConnection,
    actor: &Actor,
    id: Uuid,
) -> Result<(Case, Vec<CaseParty>)> {
    let org = actor.organization_id;
    let row = sqlx::query_as::<_, CaseRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {CASE_COLS} FROM cases WHERE organization_id = ? AND id = ?"
    )))
    .bind(org)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)?
    .ok_or(Error::NotFound(CASE))?;
    let (case, parties) = hydrate(conn, org, row).await?;
    if !case_visible(actor, &case.assigned_user_ids, &subject_workers(&parties)) {
        return Err(Error::NotFound(CASE));
    }
    Ok((case, parties))
}

/// Every case the actor may see, newest first, optionally only those in `status`.
async fn visible_cases(
    conn: &mut SqliteConnection,
    actor: &Actor,
    status: Option<CaseStatus>,
) -> Result<Vec<Case>> {
    let org = actor.organization_id;
    let rows = sqlx::query_as::<_, CaseRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {CASE_COLS} FROM cases WHERE organization_id = ? ORDER BY opened_on DESC, number DESC"
    )))
    .bind(org)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;
    let mut out = Vec::new();
    for row in rows {
        let (case, parties) = hydrate(conn, org, row).await?;
        if case_visible(actor, &case.assigned_user_ids, &subject_workers(&parties))
            && status.is_none_or(|s| s == case.status)
        {
            out.push(case);
        }
    }
    Ok(out)
}

// ---------- checks and writes ----------

/// Every assignee must be an active user in the organization who holds `CasesAccess`.
async fn check_assignees(conn: &mut SqliteConnection, org: Uuid, ids: &[Uuid]) -> Result<()> {
    for id in ids {
        let roles: Vec<(String,)> = sqlx::query_as(
            "SELECT r.role FROM users u JOIN user_roles r ON r.user_id = u.id
             WHERE u.organization_id = ? AND u.id = ? AND u.active = 1",
        )
        .bind(org)
        .bind(id)
        .fetch_all(&mut *conn)
        .await
        .map_err(db_err)?;
        if roles.is_empty() {
            return Err(field("assigned_user_ids", "must be active users"));
        }
        let roles: Vec<_> = roles
            .iter()
            .filter_map(|(r,)| hrms_core::auth::AccessRole::parse(r))
            .collect();
        if !can_hold_case(&roles) {
            return Err(field("assigned_user_ids", "must be users with case access"));
        }
    }
    Ok(())
}

async fn worker_exists(conn: &mut SqliteConnection, org: Uuid, worker_id: Uuid) -> Result<bool> {
    let n: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM workers WHERE organization_id = ? AND id = ?")
            .bind(org)
            .bind(worker_id)
            .fetch_one(&mut *conn)
            .await
            .map_err(db_err)?;
    Ok(n > 0)
}

/// The next number for `year`: one more than the highest sequence in use, so numbers never repeat.
async fn next_case_number(conn: &mut SqliteConnection, org: Uuid, year: i32) -> Result<String> {
    let numbers: Vec<(String,)> =
        sqlx::query_as("SELECT number FROM cases WHERE organization_id = ? AND number LIKE ?")
            .bind(org)
            .bind(format!("CASE-{year}-%"))
            .fetch_all(&mut *conn)
            .await
            .map_err(db_err)?;
    let last = numbers
        .iter()
        .filter_map(|(n,)| parse_case_seq(n, year))
        .max()
        .unwrap_or(0);
    Ok(format_case_number(year, last + 1))
}

async fn insert_case(tx: &mut Tx, c: &Case) -> Result<()> {
    sqlx::query(
        "INSERT INTO cases (id, organization_id, number, case_type, status, title, summary, intake_by,
         intake_channel, opened_on, outcome, closed_on, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(c.id)
    .bind(c.organization_id)
    .bind(&c.number)
    .bind(c.case_type.as_str())
    .bind(c.status.as_str())
    .bind(&c.title)
    .bind(&c.summary)
    .bind(c.intake_by)
    .bind(&c.intake_channel)
    .bind(c.opened_on)
    .bind(&c.outcome)
    .bind(c.closed_on)
    .bind(c.created_at)
    .bind(c.updated_at)
    .execute(&mut **tx)
    .await
    .map_err(db_err)?;
    Ok(())
}

async fn write_assignees(tx: &mut Tx, org: Uuid, case_id: Uuid, ids: &[Uuid]) -> Result<()> {
    for user_id in ids {
        sqlx::query(
            "INSERT INTO case_assignees (case_id, organization_id, user_id) VALUES (?, ?, ?)",
        )
        .bind(case_id)
        .bind(org)
        .bind(user_id)
        .execute(&mut **tx)
        .await
        .map_err(db_err)?;
    }
    Ok(())
}

async fn insert_party(tx: &mut Tx, org: Uuid, p: &CaseParty) -> Result<Uuid> {
    let id = new_id();
    sqlx::query(
        "INSERT INTO case_parties (id, organization_id, case_id, worker_id, name, role, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(id)
    .bind(org)
    .bind(p.case_id)
    .bind(p.worker_id)
    .bind(&p.name)
    .bind(p.role.as_str())
    .bind(now())
    .execute(&mut **tx)
    .await
    .map_err(db_err)?;
    Ok(id)
}

async fn insert_entry(tx: &mut Tx, org: Uuid, e: &CaseEntry) -> Result<()> {
    sqlx::query(
        "INSERT INTO case_entries (id, organization_id, case_id, author_user_id, kind, body, document_id, at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(e.id)
    .bind(org)
    .bind(e.case_id)
    .bind(e.author_user_id)
    .bind(&e.kind)
    .bind(&e.body)
    .bind(e.document_id)
    .bind(e.at)
    .execute(&mut **tx)
    .await
    .map_err(db_err)?;
    Ok(())
}

/// System entries written by status and outcome changes. They have no document.
async fn system_entry(
    tx: &mut Tx,
    actor: &Actor,
    case_id: Uuid,
    kind: &str,
    body: String,
) -> Result<()> {
    let e = CaseEntry {
        id: new_id(),
        case_id,
        author_user_id: actor.user_id,
        kind: kind.into(),
        body,
        document_id: None,
        at: now(),
    };
    insert_entry(tx, actor.organization_id, &e).await
}

/// The evidence document must be a confidential document in category `other` that is not archived.
async fn check_evidence_document(conn: &mut SqliteConnection, org: Uuid, doc: Uuid) -> Result<()> {
    let row: Option<(String, bool, Option<DateTime<Utc>>)> = sqlx::query_as(
        "SELECT category, confidential, archived_at FROM documents WHERE organization_id = ? AND id = ?",
    )
    .bind(org)
    .bind(doc)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_err)?;
    match row {
        Some((category, true, None)) if category == "other" => Ok(()),
        _ => Err(field(
            "document_id",
            "must be an active confidential document in category other",
        )),
    }
}

/// In-app notice to HR admins and owners (not investigators). Carries the case number only.
async fn notify_hr(tx: &mut Tx, org: Uuid, case_id: Uuid, number: &str) -> Result<()> {
    let users: Vec<(Uuid,)> = sqlx::query_as(
        "SELECT DISTINCT u.id FROM users u JOIN user_roles r ON r.user_id = u.id
         WHERE u.organization_id = ? AND u.active = 1 AND r.role IN ('owner', 'hr_admin')
         ORDER BY u.id",
    )
    .bind(org)
    .fetch_all(&mut **tx)
    .await
    .map_err(db_err)?;
    for (user_id,) in users {
        notify(
            tx,
            NewNotification {
                organization_id: org,
                user_id: Some(user_id),
                email_to: None,
                kind: "case.reported".into(),
                title: "New HR case reported".into(),
                body: format!("Case {number} was reported through self-service."),
                link: Some(format!("/cases/{case_id}")),
            },
        )
        .await?;
    }
    Ok(())
}

async fn audit_view(tx: &mut Tx, actor: &Actor, case_id: Uuid) -> Result<()> {
    audit::record(tx, actor, "view", CASE, case_id, None::<&()>, None::<&()>).await
}

// ---------- public service functions ----------

/// Opens a case. Numbers run per organization per year, from the year of `opened_on`.
pub async fn create_case(store: &Store, actor: &Actor, input: NewCase) -> Result<Case> {
    actor.require(Permission::CasesAccess)?;
    let today = now().date_naive();
    validate_new_case(&input, today)?;
    let opened_on = input.opened_on.unwrap_or(today);
    let org = actor.organization_id;
    let ids = dedupe(input.assigned_user_ids);
    let mut tx = store.begin().await?;
    check_assignees(&mut tx, org, &ids).await?;
    let number = next_case_number(&mut tx, org, opened_on.year()).await?;
    let t = now();
    let case = Case {
        id: new_id(),
        organization_id: org,
        number,
        case_type: input.case_type,
        status: CaseStatus::Open,
        title: input.title.trim().to_string(),
        summary: input.summary.trim().to_string(),
        intake_by: actor.user_id,
        intake_channel: input.intake_channel,
        opened_on,
        assigned_user_ids: ids,
        outcome: None,
        closed_on: None,
        created_at: t,
        updated_at: t,
    };
    insert_case(&mut tx, &case).await?;
    write_assignees(&mut tx, org, case.id, &case.assigned_user_ids).await?;
    audit::record(
        &mut tx,
        actor,
        "create",
        CASE,
        case.id,
        None::<&()>,
        Some(&case),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(case)
}

/// Cases the actor may see, newest first. Each returned case is audited as a `view`.
pub async fn list_cases(
    store: &Store,
    actor: &Actor,
    status: Option<CaseStatus>,
) -> Result<Vec<Case>> {
    actor.require(Permission::CasesAccess)?;
    let mut tx = store.begin().await?;
    let cases = visible_cases(&mut tx, actor, status).await?;
    for c in &cases {
        audit_view(&mut tx, actor, c.id).await?;
    }
    tx.commit().await.map_err(db_err)?;
    Ok(cases)
}

/// One case, audited as a `view`.
pub async fn get_case(store: &Store, actor: &Actor, id: Uuid) -> Result<Case> {
    actor.require(Permission::CasesAccess)?;
    let mut tx = store.begin().await?;
    let (case, _) = load_visible(&mut tx, actor, id).await?;
    audit_view(&mut tx, actor, id).await?;
    tx.commit().await.map_err(db_err)?;
    Ok(case)
}

/// Changes status, assignees and/or outcome. Closing needs an outcome. Status and outcome
/// changes also append `status_change` and `outcome` entries.
pub async fn update_case(
    store: &Store,
    actor: &Actor,
    id: Uuid,
    input: UpdateCase,
) -> Result<Case> {
    actor.require(Permission::CasesAccess)?;
    validate_update_case(&input)?;
    let org = actor.organization_id;
    let mut tx = store.begin().await?;
    let (before, _) = load_visible(&mut tx, actor, id).await?;
    let mut after = before.clone();
    if let Some(status) = input.status {
        after.status = status;
    }
    if let Some(outcome) = input.outcome {
        after.outcome = Some(outcome.trim().to_string());
    }
    if let Some(ids) = input.assigned_user_ids {
        let ids = dedupe(ids);
        check_assignees(&mut tx, org, &ids).await?;
        after.assigned_user_ids = ids;
    }
    validate_closing(after.status, after.outcome.as_deref())?;
    let today = now().date_naive();
    after.closed_on = if after.status == CaseStatus::Closed {
        before.closed_on.or(Some(today))
    } else {
        None
    };
    after.updated_at = now();

    sqlx::query(
        "UPDATE cases SET status = ?, outcome = ?, closed_on = ?, updated_at = ?
         WHERE organization_id = ? AND id = ?",
    )
    .bind(after.status.as_str())
    .bind(&after.outcome)
    .bind(after.closed_on)
    .bind(after.updated_at)
    .bind(org)
    .bind(id)
    .execute(&mut *tx)
    .await
    .map_err(db_err)?;

    if after.assigned_user_ids != before.assigned_user_ids {
        sqlx::query("DELETE FROM case_assignees WHERE organization_id = ? AND case_id = ?")
            .bind(org)
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(db_err)?;
        write_assignees(&mut tx, org, id, &after.assigned_user_ids).await?;
    }
    if after.status != before.status {
        system_entry(
            &mut tx,
            actor,
            id,
            "status_change",
            format!(
                "Status changed from {} to {}",
                before.status.as_str(),
                after.status.as_str()
            ),
        )
        .await?;
    }
    if after.outcome != before.outcome
        && let Some(outcome) = &after.outcome
    {
        system_entry(&mut tx, actor, id, "outcome", outcome.clone()).await?;
    }
    audit::record(
        &mut tx,
        actor,
        "update",
        CASE,
        id,
        Some(&before),
        Some(&after),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(after)
}

/// Adds a worker or a named person to a case, with a role.
pub async fn add_party(
    store: &Store,
    actor: &Actor,
    case_id: Uuid,
    input: NewCaseParty,
) -> Result<CaseParty> {
    actor.require(Permission::CasesAccess)?;
    validate_new_party(&input)?;
    let org = actor.organization_id;
    let mut tx = store.begin().await?;
    load_visible(&mut tx, actor, case_id).await?;
    if let Some(worker_id) = input.worker_id
        && !worker_exists(&mut tx, org, worker_id).await?
    {
        return Err(field("worker_id", "does not exist"));
    }
    let party = CaseParty {
        case_id,
        worker_id: input.worker_id,
        name: input.name,
        role: input.role,
    };
    let party_id = insert_party(&mut tx, org, &party).await?;
    audit::record(
        &mut tx,
        actor,
        "add",
        PARTY,
        party_id,
        None::<&()>,
        Some(&party),
    )
    .await?;
    audit_view(&mut tx, actor, case_id).await?;
    tx.commit().await.map_err(db_err)?;
    Ok(party)
}

/// The case's entries, oldest first, audited as a `view` of the case.
pub async fn list_entries(store: &Store, actor: &Actor, case_id: Uuid) -> Result<Vec<CaseEntry>> {
    actor.require(Permission::CasesAccess)?;
    let org = actor.organization_id;
    let mut tx = store.begin().await?;
    load_visible(&mut tx, actor, case_id).await?;
    let entries = load_entries(&mut tx, org, case_id).await?;
    audit_view(&mut tx, actor, case_id).await?;
    tx.commit().await.map_err(db_err)?;
    Ok(entries)
}

/// Appends a note, interview note or evidence entry. Entries cannot be changed or removed.
pub async fn add_entry(
    store: &Store,
    actor: &Actor,
    case_id: Uuid,
    input: NewCaseEntry,
) -> Result<CaseEntry> {
    actor.require(Permission::CasesAccess)?;
    validate_new_entry(&input)?;
    let org = actor.organization_id;
    let mut tx = store.begin().await?;
    load_visible(&mut tx, actor, case_id).await?;
    if let Some(doc) = input.document_id {
        check_evidence_document(&mut tx, org, doc).await?;
    }
    let entry = CaseEntry {
        id: new_id(),
        case_id,
        author_user_id: actor.user_id,
        kind: input.kind,
        body: input.body.trim().to_string(),
        document_id: input.document_id,
        at: now(),
    };
    insert_entry(&mut tx, org, &entry).await?;
    audit::record(
        &mut tx,
        actor,
        "create",
        ENTRY,
        entry.id,
        None::<&()>,
        Some(&entry),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(entry)
}

/// Self-service intake: a person with a worker record reports a matter. They become the reporter,
/// and HR admins and owners are notified. Anyone without a worker record, or who is an agent, is refused.
pub async fn self_intake(store: &Store, actor: &Actor, input: NewSelfCase) -> Result<Case> {
    if !actor.is_human() {
        return Err(Error::Forbidden("cases are reported by people".into()));
    }
    let worker_id = actor
        .worker_id
        .ok_or_else(|| Error::Forbidden("no worker record is linked to this user".into()))?;
    validate_new_self_case(&input)?;
    let org = actor.organization_id;
    let today = now().date_naive();
    let mut tx = store.begin().await?;
    let number = next_case_number(&mut tx, org, today.year()).await?;
    let t = now();
    let case = Case {
        id: new_id(),
        organization_id: org,
        number,
        case_type: input.case_type,
        status: CaseStatus::Open,
        title: input.title.trim().to_string(),
        summary: input.summary.trim().to_string(),
        intake_by: actor.user_id,
        intake_channel: "self".into(),
        opened_on: today,
        assigned_user_ids: vec![],
        outcome: None,
        closed_on: None,
        created_at: t,
        updated_at: t,
    };
    insert_case(&mut tx, &case).await?;
    let reporter = CaseParty {
        case_id: case.id,
        worker_id: Some(worker_id),
        name: None,
        role: PartyRole::Reporter,
    };
    insert_party(&mut tx, org, &reporter).await?;
    audit::record(
        &mut tx,
        actor,
        "create",
        CASE,
        case.id,
        None::<&()>,
        Some(&case),
    )
    .await?;
    notify_hr(&mut tx, org, case.id, &case.number).await?;
    tx.commit().await.map_err(db_err)?;
    Ok(case)
}

/// The cases the actor reported, as status only. Cases in which the actor is a subject are left out.
/// Each returned case is audited as a `view`.
pub async fn my_cases(store: &Store, actor: &Actor) -> Result<Vec<MyCase>> {
    if !actor.is_human() {
        return Err(Error::Forbidden("cases are reported by people".into()));
    }
    let Some(worker_id) = actor.worker_id else {
        return Ok(vec![]);
    };
    let org = actor.organization_id;
    let mut tx = store.begin().await?;
    let rows = sqlx::query_as::<_, CaseRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {CASE_COLS} FROM cases
         WHERE organization_id = ? AND id IN (
             SELECT case_id FROM case_parties
             WHERE organization_id = ? AND role = 'reporter' AND worker_id = ?)
         ORDER BY updated_at DESC"
    )))
    .bind(org)
    .bind(org)
    .bind(worker_id)
    .fetch_all(&mut *tx)
    .await
    .map_err(db_err)?;
    let mut out = Vec::new();
    for row in rows {
        let (case, parties) = hydrate(&mut tx, org, row).await?;
        let is_subject = subject_workers(&parties).contains(&worker_id);
        if is_subject {
            continue;
        }
        audit_view(&mut tx, actor, case.id).await?;
        out.push(MyCase {
            id: case.id,
            number: case.number,
            case_type: case.case_type,
            status: case.status,
            title: case.title,
            opened_on: case.opened_on,
            closed_on: case.closed_on,
            updated_at: case.updated_at,
        });
    }
    tx.commit().await.map_err(db_err)?;
    Ok(out)
}

/// A person who may be assigned to a case (`GET /cases/assignees`).
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct CaseAssignee {
    pub id: Uuid,
    pub display_name: String,
    pub email: String,
}

/// The parties to a case, oldest first. Same access and visibility as `get_case`, and audited as a
/// `view` of the case in the same way.
pub async fn list_parties(store: &Store, actor: &Actor, case_id: Uuid) -> Result<Vec<CaseParty>> {
    actor.require(Permission::CasesAccess)?;
    let mut tx = store.begin().await?;
    let (_, parties) = load_visible(&mut tx, actor, case_id).await?;
    audit_view(&mut tx, actor, case_id).await?;
    tx.commit().await.map_err(db_err)?;
    Ok(parties)
}

/// Active users in the organization whose roles grant `CasesAccess`, ordered by display name.
/// The list is derived from `hrms_core::auth::Permission::CasesAccess`. `CasesAccess` required.
pub async fn list_assignees(store: &Store, actor: &Actor) -> Result<Vec<CaseAssignee>> {
    actor.require(Permission::CasesAccess)?;
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    let rows: Vec<(Uuid, String, String, String)> = sqlx::query_as(
        "SELECT u.id, u.display_name, u.email, r.role FROM users u
         JOIN user_roles r ON r.user_id = u.id
         WHERE u.organization_id = ? AND u.active = 1
         ORDER BY u.display_name, u.id",
    )
    .bind(actor.organization_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;
    // Rows for one user are adjacent (ordered by name, then id), so group them as they come.
    let mut grouped: Vec<(CaseAssignee, Vec<hrms_core::auth::AccessRole>)> = Vec::new();
    for (id, display_name, email, role) in rows {
        let role = hrms_core::auth::AccessRole::parse(&role);
        match grouped.last_mut() {
            Some((person, roles)) if person.id == id => roles.extend(role),
            _ => grouped.push((
                CaseAssignee {
                    id,
                    display_name,
                    email,
                },
                role.into_iter().collect(),
            )),
        }
    }
    Ok(grouped
        .into_iter()
        .filter(|(_, roles)| can_hold_case(roles))
        .map(|(person, _)| person)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audit::{AuditQuery, list as audit_list};
    use crate::documents::upload_document;
    use crate::testing::{actor_with, setup};
    use crate::users::{NewUser, authenticate, create_token, create_user};
    use crate::{organization, workers};
    use hrms_core::auth::{AccessRole, ActorType};
    use hrms_core::documents::{DocumentCategory, NewDocument, encode_base64};
    use hrms_core::organization::{Address, NewLegalEmployer};
    use hrms_core::workers::{FlsaStatus, NewWorker, WorkerStatus, WorkerType};

    fn day(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    fn new_case(opened_on: Option<NaiveDate>, assigned: Vec<Uuid>) -> NewCase {
        NewCase {
            case_type: CaseType::Complaint,
            title: "Break room conflict".into(),
            summary: "Two employees disagree about the schedule".into(),
            intake_channel: "hr".into(),
            opened_on,
            assigned_user_ids: assigned,
        }
    }

    fn self_case() -> NewSelfCase {
        NewSelfCase {
            case_type: CaseType::HarassmentDiscrimination,
            title: "Comments in the warehouse".into(),
            summary: "A supervisor made remarks about my accent".into(),
        }
    }

    fn denied<T: std::fmt::Debug>(r: Result<T>) {
        assert!(
            matches!(r, Err(Error::Forbidden(_))),
            "expected forbidden, got {r:?}"
        );
    }

    fn not_found<T: std::fmt::Debug>(r: Result<T>) {
        assert!(
            matches!(r, Err(Error::NotFound(_))),
            "expected not found, got {r:?}"
        );
    }

    fn invalid_field<T: std::fmt::Debug>(r: Result<T>, name: &str) {
        let Err(Error::Validation(errs)) = r else {
            panic!("expected validation error on {name}, got {r:?}")
        };
        assert!(errs.iter().any(|e| e.field == name), "{errs:?}");
    }

    async fn employer(store: &Store, owner: &Actor) -> Uuid {
        organization::create_legal_employer(
            store,
            owner,
            NewLegalEmployer {
                name: "Studio LLC".into(),
                ein: None,
                address: Address {
                    line1: "1 Main St".into(),
                    line2: None,
                    city: "Orlando".into(),
                    state: "FL".into(),
                    postal_code: "32801".into(),
                },
            },
        )
        .await
        .unwrap()
        .id
    }

    /// A worker record, created by the owner.
    async fn worker(store: &Store, owner: &Actor) -> Uuid {
        let employer_id = employer(store, owner).await;
        workers::create_worker(
            store,
            owner,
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
                legal_employer_id: employer_id,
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
        .unwrap()
        .id
    }

    /// A user with the given roles, optionally linked to a worker record.
    async fn user_actor(
        store: &Store,
        owner: &Actor,
        roles: &[AccessRole],
        worker_id: Option<Uuid>,
    ) -> Actor {
        let u = create_user(
            store,
            owner,
            NewUser {
                email: format!("{}@test.dev", new_id()),
                display_name: "Someone".into(),
                password: None,
                roles: roles.to_vec(),
                worker_id,
            },
        )
        .await
        .unwrap();
        let t = create_token(store, owner, u.id, "test", ActorType::User)
            .await
            .unwrap();
        authenticate(store, &t).await.unwrap()
    }

    async fn notification_count(store: &Store, user: Uuid) -> i64 {
        sqlx::query_scalar("SELECT COUNT(*) FROM notifications WHERE user_id = ?")
            .bind(user)
            .fetch_one(&store.pool)
            .await
            .unwrap()
    }

    async fn audit_actions(store: &Store, owner: &Actor, id: Uuid) -> Vec<String> {
        audit_list(
            store,
            owner,
            &AuditQuery {
                entity_id: Some(id),
                ..Default::default()
            },
        )
        .await
        .unwrap()
        .into_iter()
        .map(|l| l.action)
        .collect()
    }

    #[tokio::test]
    async fn case_numbers_run_per_year() {
        let (store, owner) = setup().await;
        let a = create_case(&store, &owner, new_case(Some(day(2025, 3, 1)), vec![]))
            .await
            .unwrap();
        let b = create_case(&store, &owner, new_case(Some(day(2025, 4, 1)), vec![]))
            .await
            .unwrap();
        let c = create_case(&store, &owner, new_case(Some(day(2026, 1, 5)), vec![]))
            .await
            .unwrap();
        assert_eq!(a.number, "CASE-2025-0001");
        assert_eq!(b.number, "CASE-2025-0002");
        assert_eq!(c.number, "CASE-2026-0001");
        assert_eq!(get_case(&store, &owner, a.id).await.unwrap(), a);
    }

    #[tokio::test]
    async fn investigator_sees_only_assigned_cases() {
        let (store, owner) = setup().await;
        let inv = actor_with(&store, &owner, &[AccessRole::Investigator]).await;
        let mine = create_case(
            &store,
            &owner,
            new_case(Some(day(2026, 5, 1)), vec![inv.user_id]),
        )
        .await
        .unwrap();
        let other = create_case(&store, &owner, new_case(Some(day(2026, 5, 2)), vec![]))
            .await
            .unwrap();
        assert!(get_case(&store, &inv, mine.id).await.is_ok());
        not_found(get_case(&store, &inv, other.id).await);
        not_found(list_entries(&store, &inv, other.id).await);
        let visible = list_cases(&store, &inv, None).await.unwrap();
        assert_eq!(visible.iter().map(|c| c.id).collect::<Vec<_>>(), [mine.id]);
    }

    #[tokio::test]
    async fn assignees_must_hold_case_access() {
        let (store, owner) = setup().await;
        let manager = actor_with(&store, &owner, &[AccessRole::Manager]).await;
        invalid_field(
            create_case(&store, &owner, new_case(None, vec![manager.user_id])).await,
            "assigned_user_ids",
        );
    }

    #[tokio::test]
    async fn subject_never_sees_the_case_even_with_hr_roles() {
        let (store, owner) = setup().await;
        let w = worker(&store, &owner).await;
        let subject_hr = user_actor(&store, &owner, &[AccessRole::HrAdmin], Some(w)).await;
        let case = create_case(&store, &owner, new_case(Some(day(2026, 6, 1)), vec![]))
            .await
            .unwrap();
        add_party(
            &store,
            &owner,
            case.id,
            NewCaseParty {
                worker_id: Some(w),
                name: None,
                role: PartyRole::Subject,
            },
        )
        .await
        .unwrap();
        not_found(get_case(&store, &subject_hr, case.id).await);
        assert!(
            list_cases(&store, &subject_hr, None)
                .await
                .unwrap()
                .is_empty()
        );
        assert!(get_case(&store, &owner, case.id).await.is_ok());
    }

    #[tokio::test]
    async fn managers_and_agents_are_refused() {
        let (store, owner) = setup().await;
        let manager = actor_with(&store, &owner, &[AccessRole::Manager]).await;
        denied(create_case(&store, &manager, new_case(None, vec![])).await);
        let agent = Actor {
            actor_type: ActorType::Agent,
            ..owner.clone()
        };
        denied(list_cases(&store, &agent, None).await);
        denied(create_case(&store, &agent, new_case(None, vec![])).await);
    }

    #[tokio::test]
    async fn self_intake_notifies_hr_only_and_reporter_sees_status() {
        let (store, owner) = setup().await;
        let hr = actor_with(&store, &owner, &[AccessRole::HrAdmin]).await;
        let inv = actor_with(&store, &owner, &[AccessRole::Investigator]).await;
        let w = worker(&store, &owner).await;
        let reporter = user_actor(&store, &owner, &[AccessRole::Employee], Some(w)).await;

        let case = self_intake(&store, &reporter, self_case()).await.unwrap();
        assert_eq!(case.intake_channel, "self");
        assert_eq!(case.status, CaseStatus::Open);
        assert_eq!(notification_count(&store, owner.user_id).await, 1);
        assert_eq!(notification_count(&store, hr.user_id).await, 1);
        assert_eq!(notification_count(&store, inv.user_id).await, 0);
        assert_eq!(notification_count(&store, reporter.user_id).await, 0);

        let mine = my_cases(&store, &reporter).await.unwrap();
        assert_eq!(mine.len(), 1);
        assert_eq!(mine[0].id, case.id);
        assert_eq!(mine[0].status, CaseStatus::Open);
        assert!(my_cases(&store, &hr).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn self_intake_needs_a_worker_record_and_a_person() {
        let (store, owner) = setup().await;
        denied(self_intake(&store, &owner, self_case()).await);
        let agent = Actor {
            actor_type: ActorType::Agent,
            worker_id: Some(Uuid::now_v7()),
            ..owner.clone()
        };
        denied(self_intake(&store, &agent, self_case()).await);
    }

    #[tokio::test]
    async fn subject_does_not_see_own_reported_case() {
        let (store, owner) = setup().await;
        let w = worker(&store, &owner).await;
        let reporter = user_actor(&store, &owner, &[AccessRole::Employee], Some(w)).await;
        let case = create_case(&store, &owner, new_case(None, vec![]))
            .await
            .unwrap();
        add_party(
            &store,
            &owner,
            case.id,
            NewCaseParty {
                worker_id: Some(w),
                name: None,
                role: PartyRole::Reporter,
            },
        )
        .await
        .unwrap();
        add_party(
            &store,
            &owner,
            case.id,
            NewCaseParty {
                worker_id: Some(w),
                name: None,
                role: PartyRole::Subject,
            },
        )
        .await
        .unwrap();
        assert!(my_cases(&store, &reporter).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn every_read_is_audited_as_view() {
        let (store, owner) = setup().await;
        let case = create_case(&store, &owner, new_case(None, vec![]))
            .await
            .unwrap();
        get_case(&store, &owner, case.id).await.unwrap();
        list_entries(&store, &owner, case.id).await.unwrap();
        let actions = audit_actions(&store, &owner, case.id).await;
        assert!(
            actions.iter().filter(|a| *a == "view").count() >= 2,
            "{actions:?}"
        );
        assert!(actions.contains(&"create".to_string()));
    }

    #[tokio::test]
    async fn closing_needs_an_outcome_and_writes_entries() {
        let (store, owner) = setup().await;
        let case = create_case(&store, &owner, new_case(None, vec![]))
            .await
            .unwrap();
        invalid_field(
            update_case(
                &store,
                &owner,
                case.id,
                UpdateCase {
                    status: Some(CaseStatus::Closed),
                    ..Default::default()
                },
            )
            .await,
            "outcome",
        );
        let closed = update_case(
            &store,
            &owner,
            case.id,
            UpdateCase {
                status: Some(CaseStatus::Closed),
                outcome: Some("Coaching completed".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(closed.status, CaseStatus::Closed);
        assert_eq!(closed.outcome.as_deref(), Some("Coaching completed"));
        assert!(closed.closed_on.is_some());
        let kinds: Vec<_> = list_entries(&store, &owner, case.id)
            .await
            .unwrap()
            .into_iter()
            .map(|e| e.kind)
            .collect();
        assert!(kinds.contains(&"status_change".to_string()));
        assert!(kinds.contains(&"outcome".to_string()));
    }

    #[tokio::test]
    async fn entries_are_append_only() {
        let (store, owner) = setup().await;
        let case = create_case(&store, &owner, new_case(None, vec![]))
            .await
            .unwrap();
        let entry = add_entry(
            &store,
            &owner,
            case.id,
            NewCaseEntry {
                kind: "note".into(),
                body: "Spoke with both parties".into(),
                document_id: None,
            },
        )
        .await
        .unwrap();
        assert!(
            sqlx::query("UPDATE case_entries SET body = 'changed' WHERE id = ?")
                .bind(entry.id)
                .execute(&store.pool)
                .await
                .is_err()
        );
        assert!(
            sqlx::query("DELETE FROM case_entries WHERE id = ?")
                .bind(entry.id)
                .execute(&store.pool)
                .await
                .is_err()
        );
        let entries = list_entries(&store, &owner, case.id).await.unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].body, "Spoke with both parties");
    }

    #[tokio::test]
    async fn evidence_must_be_a_confidential_other_document() {
        let (store, owner) = setup().await;
        let case = create_case(&store, &owner, new_case(None, vec![]))
            .await
            .unwrap();
        let upload = |confidential: bool| NewDocument {
            worker_id: None,
            category: DocumentCategory::Other,
            title: "Email export".into(),
            filename: "export.txt".into(),
            content_type: "text/plain".into(),
            content_base64: encode_base64(b"hello"),
            expires_on: None,
            confidential,
        };
        let open_doc = upload_document(&store, &owner, upload(false))
            .await
            .unwrap();
        let secret_doc = upload_document(&store, &owner, upload(true)).await.unwrap();

        invalid_field(
            add_entry(
                &store,
                &owner,
                case.id,
                NewCaseEntry {
                    kind: "evidence".into(),
                    body: "Export".into(),
                    document_id: Some(open_doc.id),
                },
            )
            .await,
            "document_id",
        );
        let ok = add_entry(
            &store,
            &owner,
            case.id,
            NewCaseEntry {
                kind: "evidence".into(),
                body: "Export".into(),
                document_id: Some(secret_doc.id),
            },
        )
        .await
        .unwrap();
        assert_eq!(ok.document_id, Some(secret_doc.id));
    }

    #[tokio::test]
    async fn party_worker_must_exist() {
        let (store, owner) = setup().await;
        let case = create_case(&store, &owner, new_case(None, vec![]))
            .await
            .unwrap();
        invalid_field(
            add_party(
                &store,
                &owner,
                case.id,
                NewCaseParty {
                    worker_id: Some(Uuid::now_v7()),
                    name: None,
                    role: PartyRole::Witness,
                },
            )
            .await,
            "worker_id",
        );
    }

    #[tokio::test]
    async fn other_organizations_cannot_see_cases() {
        let (store, owner) = setup().await;
        let case = create_case(&store, &owner, new_case(None, vec![]))
            .await
            .unwrap();
        let other = Actor {
            organization_id: new_id(),
            ..owner.clone()
        };
        not_found(get_case(&store, &other, case.id).await);
        assert!(list_cases(&store, &other, None).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn list_filters_by_status() {
        let (store, owner) = setup().await;
        let open = create_case(&store, &owner, new_case(None, vec![]))
            .await
            .unwrap();
        let other = create_case(&store, &owner, new_case(None, vec![]))
            .await
            .unwrap();
        update_case(
            &store,
            &owner,
            other.id,
            UpdateCase {
                status: Some(CaseStatus::Investigating),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let investigating = list_cases(&store, &owner, Some(CaseStatus::Investigating))
            .await
            .unwrap();
        assert_eq!(
            investigating.iter().map(|c| c.id).collect::<Vec<_>>(),
            [other.id]
        );
        assert_eq!(list_cases(&store, &owner, None).await.unwrap().len(), 2);
        let _ = open;
    }

    #[tokio::test]
    async fn parties_list_follows_case_visibility_and_is_audited() {
        let (store, owner) = setup().await;
        let w = worker(&store, &owner).await;
        let inv = actor_with(&store, &owner, &[AccessRole::Investigator]).await;
        let manager = actor_with(&store, &owner, &[AccessRole::Manager]).await;
        let case = create_case(&store, &owner, new_case(None, vec![inv.user_id]))
            .await
            .unwrap();
        add_party(
            &store,
            &owner,
            case.id,
            NewCaseParty {
                worker_id: None,
                name: Some("Jordan Vendor".into()),
                role: PartyRole::Witness,
            },
        )
        .await
        .unwrap();
        add_party(
            &store,
            &owner,
            case.id,
            NewCaseParty {
                worker_id: Some(w),
                name: None,
                role: PartyRole::Subject,
            },
        )
        .await
        .unwrap();

        let parties = list_parties(&store, &owner, case.id).await.unwrap();
        assert_eq!(parties.len(), 2);
        assert!(
            parties
                .iter()
                .any(|p| p.name.as_deref() == Some("Jordan Vendor"))
        );
        assert!(parties.iter().any(|p| p.worker_id == Some(w)));
        assert_eq!(list_parties(&store, &inv, case.id).await.unwrap().len(), 2);

        denied(list_parties(&store, &manager, case.id).await);
        let agent = Actor {
            actor_type: ActorType::Agent,
            ..owner.clone()
        };
        denied(list_parties(&store, &agent, case.id).await);
        let stranger = actor_with(&store, &owner, &[AccessRole::Investigator]).await;
        not_found(list_parties(&store, &stranger, case.id).await);
        let other_org = Actor {
            organization_id: new_id(),
            ..owner.clone()
        };
        not_found(list_parties(&store, &other_org, case.id).await);
        not_found(list_parties(&store, &owner, Uuid::nil()).await);

        let actions = audit_actions(&store, &owner, case.id).await;
        assert!(actions.iter().any(|a| a == "view"), "{actions:?}");
    }

    #[tokio::test]
    async fn assignees_are_active_users_who_can_hold_cases() {
        let (store, owner) = setup().await;
        let hr = actor_with(&store, &owner, &[AccessRole::HrAdmin]).await;
        let inv = actor_with(&store, &owner, &[AccessRole::Investigator]).await;
        let manager = actor_with(&store, &owner, &[AccessRole::Manager]).await;
        let employee = actor_with(&store, &owner, &[AccessRole::Employee]).await;
        let inactive = actor_with(&store, &owner, &[AccessRole::Investigator]).await;
        sqlx::query("UPDATE users SET active = 0 WHERE id = ?")
            .bind(inactive.user_id)
            .execute(&store.pool)
            .await
            .unwrap();

        let people = list_assignees(&store, &inv).await.unwrap();
        let ids: Vec<Uuid> = people.iter().map(|p| p.id).collect();
        assert!(ids.contains(&owner.user_id));
        assert!(ids.contains(&hr.user_id));
        assert!(ids.contains(&inv.user_id));
        assert!(!ids.contains(&manager.user_id));
        assert!(!ids.contains(&employee.user_id));
        assert!(!ids.contains(&inactive.user_id));
        let mut unique = ids.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), ids.len(), "each person appears once");
        let names: Vec<&str> = people.iter().map(|p| p.display_name.as_str()).collect();
        let mut sorted = names.clone();
        sorted.sort();
        assert_eq!(names, sorted, "ordered by display name");
        let me = people.iter().find(|p| p.id == inv.user_id).unwrap();
        assert!(me.email.ends_with("@test.dev"));

        denied(list_assignees(&store, &manager).await);
        let agent = Actor {
            actor_type: ActorType::Agent,
            ..owner.clone()
        };
        denied(list_assignees(&store, &agent).await);
        let other_org = Actor {
            organization_id: new_id(),
            ..owner.clone()
        };
        assert!(list_assignees(&store, &other_org).await.unwrap().is_empty());
    }
}
