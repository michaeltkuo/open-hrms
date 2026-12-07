//! WP-507: compliance dashboard (RPT-9). Reads the onboarding, documents, training, policies and
//! offboarding tables and turns them into attention items (rules in `hrms_core::compliance`).
//! Reads need `OnboardingRead` or `ReportsRead`. The daily digest is a system job with no actor.
//!
//! Lock rule: the in-memory test store has one connection. Reads use a short-lived pool connection
//! that is dropped before any transaction opens; nothing here calls a service that opens its own
//! transaction while one is held.
use std::collections::{HashMap, HashSet};

use chrono::{DateTime, NaiveDate, Utc};
use hrms_core::auth::{AccessRole, Actor, Permission};
use hrms_core::compliance::*;
use hrms_core::training::{Record, current_record};
use hrms_core::workers::{WorkerStatus, WorkerType};
use hrms_core::{Error, Result};
use serde_json::{Map, Value};
use sqlx::sqlite::SqliteConnection;
use uuid::Uuid;

use crate::Store;
use crate::db::db_err;
use crate::notifications::notify_permission_holders;

/// Notification kind for the daily digest. Used to send at most one digest per organization per day.
const DIGEST_KIND: &str = "compliance_digest";
/// Link in the digest and the dashboard route.
const DASHBOARD_LINK: &str = "/compliance";
/// Answer key for the work authorization expiry on the I-9 Section 1 form.
const WORK_AUTH_KEY: &str = "work_authorization_expires";

fn require_read(actor: &Actor) -> Result<()> {
    if actor.has(Permission::OnboardingRead) || actor.has(Permission::ReportsRead) {
        Ok(())
    } else {
        Err(Error::Forbidden("OnboardingRead or ReportsRead".into()))
    }
}

fn person(preferred: Option<String>, first: &str, last: &str) -> String {
    match preferred {
        Some(p) => p,
        None => format!("{first} {last}"),
    }
}

fn worker_link(worker_id: Uuid) -> String {
    format!("/workers/{worker_id}")
}

// ---------- rows ----------

#[derive(sqlx::FromRow)]
struct OnboardingTaskRow {
    worker_id: Uuid,
    key: String,
    due_date: Option<NaiveDate>,
    start_date: NaiveDate,
    legal_first_name: String,
    legal_last_name: String,
    preferred_name: Option<String>,
}

#[derive(sqlx::FromRow)]
struct I9AnswersRow {
    worker_id: Uuid,
    data_enc: Option<Vec<u8>>,
    legal_first_name: String,
    legal_last_name: String,
    preferred_name: Option<String>,
}

#[derive(sqlx::FromRow)]
struct DocumentRow {
    id: Uuid,
    worker_id: Option<Uuid>,
    title: String,
    expires_on: NaiveDate,
    legal_first_name: Option<String>,
    legal_last_name: Option<String>,
    preferred_name: Option<String>,
}

#[derive(sqlx::FromRow)]
struct CertificationRow {
    id: Uuid,
    organization_id: Uuid,
    worker_id: Uuid,
    item_id: Uuid,
    completed_on: NaiveDate,
    expires_on: Option<NaiveDate>,
    document_id: Option<Uuid>,
    certificate_number: Option<String>,
    verified_by: Option<Uuid>,
    created_at: DateTime<Utc>,
    item_name: String,
    legal_first_name: String,
    legal_last_name: String,
    preferred_name: Option<String>,
}

#[derive(sqlx::FromRow)]
struct PolicyRow {
    id: Uuid,
    title: String,
    version: i32,
    worker_types: String,
    published_at: DateTime<Utc>,
}

#[derive(sqlx::FromRow)]
struct PolicyWorkerRow {
    id: Uuid,
    legal_first_name: String,
    legal_last_name: String,
    preferred_name: Option<String>,
    worker_type: String,
    status: String,
}

#[derive(sqlx::FromRow)]
struct OffboardingTaskRow {
    offboarding_id: Uuid,
    worker_id: Uuid,
    title: String,
    due_on: NaiveDate,
    legal_first_name: String,
    legal_last_name: String,
    preferred_name: Option<String>,
}

// ---------- collection (one connection, no transaction) ----------

/// Every attention item for one organization on `today`, unsorted. The caller holds the connection
/// and nothing else from the pool.
async fn collect(
    conn: &mut SqliteConnection,
    store: &Store,
    org: Uuid,
    today: NaiveDate,
) -> Result<Vec<ComplianceItem>> {
    let mut items = Vec::new();
    onboarding_items(conn, store, org, today, &mut items).await?;
    document_items(conn, org, today, &mut items).await?;
    certification_items(conn, org, today, &mut items).await?;
    policy_items(conn, org, today, &mut items).await?;
    offboarding_items(conn, org, today, &mut items).await?;
    Ok(items)
}

/// I-9 Section 1 missing, Section 2, new-hire report, E-Verify (open tasks), and work authorization
/// expiry (from the Section 1 answers, decrypted here and never returned).
async fn onboarding_items(
    conn: &mut SqliteConnection,
    store: &Store,
    org: Uuid,
    today: NaiveDate,
    items: &mut Vec<ComplianceItem>,
) -> Result<()> {
    let tasks = sqlx::query_as::<_, OnboardingTaskRow>(
        "SELECT t.worker_id, t.key, t.due_date, c.start_date,
                w.legal_first_name, w.legal_last_name, w.preferred_name
         FROM onboarding_tasks t
         JOIN onboarding_checklists c ON c.id = t.checklist_id
         JOIN workers w ON w.id = t.worker_id
         WHERE t.organization_id = ? AND c.status = 'open' AND t.status = 'open'
           AND t.key IN ('i9_section1', 'i9_section2', 'new_hire_report', 'everify')",
    )
    .bind(org)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;
    for t in tasks {
        let name = person(t.preferred_name, &t.legal_first_name, &t.legal_last_name);
        let (kind, title, due) = match t.key.as_str() {
            "i9_section1" => {
                if t.start_date > today {
                    continue;
                }
                (
                    ItemKind::I9Section1Missing,
                    "Form I-9, Section 1",
                    Some(t.start_date),
                )
            }
            "i9_section2" => match t.due_date {
                Some(due) => (
                    ItemKind::I9Section2,
                    "Form I-9, Section 2 (employer)",
                    Some(due),
                ),
                None => continue,
            },
            "new_hire_report" => match t.due_date {
                Some(due) => (ItemKind::NewHireReport, "State new-hire report", Some(due)),
                None => continue,
            },
            "everify" => match t.due_date {
                Some(due) => (ItemKind::Everify, "E-Verify case", Some(due)),
                None => continue,
            },
            _ => continue,
        };
        // Section 1 is overdue as soon as it is missing on the start date.
        let severity = if kind == ItemKind::I9Section1Missing {
            Severity::Overdue
        } else {
            severity_for_due(due.unwrap_or(today), today)
        };
        items.push(ComplianceItem {
            kind,
            severity,
            worker_id: Some(t.worker_id),
            worker_name: Some(name),
            due_date: due,
            title: title.into(),
            link: worker_link(t.worker_id),
        });
    }

    let i9 = sqlx::query_as::<_, I9AnswersRow>(
        "SELECT t.worker_id, t.data_enc, w.legal_first_name, w.legal_last_name, w.preferred_name
         FROM onboarding_tasks t
         JOIN workers w ON w.id = t.worker_id
         WHERE t.organization_id = ? AND t.key = 'i9_section1' AND t.status = 'done'
           AND t.data_enc IS NOT NULL",
    )
    .bind(org)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;
    for row in i9 {
        let Some(bytes) = row.data_enc else { continue };
        // Decrypted here only to read the expiry date; the answers themselves are not returned.
        let json = store.crypto.decrypt_str(&bytes)?;
        let answers: Map<String, Value> = serde_json::from_str(&json).map_err(Error::internal)?;
        let Some(expires) = answers
            .get(WORK_AUTH_KEY)
            .and_then(Value::as_str)
            .and_then(|s| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok())
        else {
            continue;
        };
        let Some(severity) = severity_for_expiry(expires, today, WORK_AUTH_HORIZON_DAYS) else {
            continue;
        };
        items.push(ComplianceItem {
            kind: ItemKind::WorkAuthorizationExpiring,
            severity,
            worker_id: Some(row.worker_id),
            worker_name: Some(person(
                row.preferred_name,
                &row.legal_first_name,
                &row.legal_last_name,
            )),
            due_date: Some(expires),
            title: "Work authorization expires".into(),
            link: worker_link(row.worker_id),
        });
    }
    Ok(())
}

/// Documents with an expiry on or before 30 days from today (expired ones stay listed until
/// archived or renewed). Archived documents are left out.
async fn document_items(
    conn: &mut SqliteConnection,
    org: Uuid,
    today: NaiveDate,
    items: &mut Vec<ComplianceItem>,
) -> Result<()> {
    let cutoff = today + chrono::Duration::days(EXPIRY_SOON_DAYS);
    let rows = sqlx::query_as::<_, DocumentRow>(
        "SELECT d.id, d.worker_id, d.title, d.expires_on,
                w.legal_first_name, w.legal_last_name, w.preferred_name
         FROM documents d
         LEFT JOIN workers w ON w.id = d.worker_id
         WHERE d.organization_id = ? AND d.archived_at IS NULL
           AND d.expires_on IS NOT NULL AND d.expires_on <= ?",
    )
    .bind(org)
    .bind(cutoff)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;
    for r in rows {
        let Some(severity) = severity_for_expiry(r.expires_on, today, EXPIRY_SOON_DAYS) else {
            continue;
        };
        let worker_name = match (&r.legal_first_name, &r.legal_last_name) {
            (Some(first), Some(last)) => Some(person(r.preferred_name, first, last)),
            _ => None,
        };
        items.push(ComplianceItem {
            kind: ItemKind::DocumentExpiring,
            severity,
            worker_id: r.worker_id,
            worker_name,
            due_date: Some(r.expires_on),
            title: r.title,
            link: format!("/documents/{}", r.id),
        });
    }
    Ok(())
}

/// Certifications (active catalog items of kind `certification`) whose current completion has
/// expired or expires within 30 days. Each worker and item counts once, using the completion that
/// matters today (`hrms_core::training::current_record`).
async fn certification_items(
    conn: &mut SqliteConnection,
    org: Uuid,
    today: NaiveDate,
    items: &mut Vec<ComplianceItem>,
) -> Result<()> {
    let rows = sqlx::query_as::<_, CertificationRow>(
        "SELECT r.id, r.organization_id, r.worker_id, r.item_id, r.completed_on, r.expires_on,
                r.document_id, r.certificate_number, r.verified_by, r.created_at,
                i.name AS item_name, w.legal_first_name, w.legal_last_name, w.preferred_name
         FROM training_records r
         JOIN training_items i ON i.id = r.item_id
         JOIN workers w ON w.id = r.worker_id
         WHERE r.organization_id = ? AND i.active = 1 AND i.kind = 'certification'",
    )
    .bind(org)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;

    let mut names: HashMap<(Uuid, Uuid), (String, String)> = HashMap::new();
    let mut records: Vec<Record> = Vec::with_capacity(rows.len());
    for r in rows {
        names.entry((r.worker_id, r.item_id)).or_insert_with(|| {
            (
                person(
                    r.preferred_name.clone(),
                    &r.legal_first_name,
                    &r.legal_last_name,
                ),
                r.item_name.clone(),
            )
        });
        records.push(Record {
            id: r.id,
            organization_id: r.organization_id,
            worker_id: r.worker_id,
            item_id: r.item_id,
            completed_on: r.completed_on,
            expires_on: r.expires_on,
            document_id: r.document_id,
            certificate_number: r.certificate_number,
            verified_by: r.verified_by,
            created_at: r.created_at,
        });
    }

    let mut by_pair: HashMap<(Uuid, Uuid), Vec<&Record>> = HashMap::new();
    for r in &records {
        by_pair.entry((r.worker_id, r.item_id)).or_default().push(r);
    }
    for group in by_pair.values() {
        let Some(current) = current_record(group) else {
            continue;
        };
        let Some(expires) = current.expires_on else {
            continue;
        };
        let Some(severity) = severity_for_expiry(expires, today, EXPIRY_SOON_DAYS) else {
            continue;
        };
        let (worker_name, item_name) = names
            .get(&(current.worker_id, current.item_id))
            .cloned()
            .unwrap_or_default();
        items.push(ComplianceItem {
            kind: ItemKind::CertificationExpiring,
            severity,
            worker_id: Some(current.worker_id),
            worker_name: Some(worker_name),
            due_date: Some(expires),
            title: item_name,
            link: worker_link(current.worker_id),
        });
    }
    Ok(())
}

/// Required (`required_at_onboarding`) published policies: every applicable worker who has not
/// acknowledged the current version, once the grace period has passed.
async fn policy_items(
    conn: &mut SqliteConnection,
    org: Uuid,
    today: NaiveDate,
    items: &mut Vec<ComplianceItem>,
) -> Result<()> {
    let policies = sqlx::query_as::<_, PolicyRow>(
        "SELECT id, title, version, worker_types, published_at FROM policies
         WHERE organization_id = ? AND status = 'published' AND required_at_onboarding = 1
           AND published_at IS NOT NULL",
    )
    .bind(org)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;
    if policies.is_empty() {
        return Ok(());
    }
    let workers = sqlx::query_as::<_, PolicyWorkerRow>(
        "SELECT id, legal_first_name, legal_last_name, preferred_name, worker_type, status
         FROM workers WHERE organization_id = ?",
    )
    .bind(org)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;
    let acked: HashSet<(Uuid, i32, Uuid)> = sqlx::query_as::<_, (Uuid, i32, Uuid)>(
        "SELECT policy_id, policy_version, worker_id FROM policy_acknowledgements
         WHERE organization_id = ?",
    )
    .bind(org)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?
    .into_iter()
    .collect();

    for p in policies {
        let published_on = p.published_at.date_naive();
        if !policy_overdue(published_on, today) {
            continue;
        }
        let Some(due) = policy_due_date(published_on) else {
            continue;
        };
        let types: Vec<WorkerType> =
            serde_json::from_str(&p.worker_types).map_err(Error::internal)?;
        for w in &workers {
            let worker_type = WorkerType::parse(&w.worker_type)
                .ok_or_else(|| Error::internal("unknown worker type"))?;
            let status = WorkerStatus::parse(&w.status)
                .ok_or_else(|| Error::internal("unknown worker status"))?;
            if !hrms_core::policies::policy_applies(&types, worker_type, status) {
                continue;
            }
            if acked.contains(&(p.id, p.version, w.id)) {
                continue;
            }
            items.push(ComplianceItem {
                kind: ItemKind::PolicyUnacknowledged,
                severity: Severity::Overdue,
                worker_id: Some(w.id),
                worker_name: Some(person(
                    w.preferred_name.clone(),
                    &w.legal_first_name,
                    &w.legal_last_name,
                )),
                due_date: Some(due),
                title: format!("Policy: {}", p.title),
                link: format!("/policies/{}", p.id),
            });
        }
    }
    Ok(())
}

/// Open offboarding tasks with a due date, on open offboardings.
async fn offboarding_items(
    conn: &mut SqliteConnection,
    org: Uuid,
    today: NaiveDate,
    items: &mut Vec<ComplianceItem>,
) -> Result<()> {
    let rows = sqlx::query_as::<_, OffboardingTaskRow>(
        "SELECT o.id AS offboarding_id, o.worker_id, t.title, t.due_on,
                w.legal_first_name, w.legal_last_name, w.preferred_name
         FROM offboarding_tasks t
         JOIN offboardings o ON o.id = t.offboarding_id
         JOIN workers w ON w.id = o.worker_id
         WHERE t.organization_id = ? AND o.status = 'open' AND t.status = 'open'
           AND t.due_on IS NOT NULL",
    )
    .bind(org)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_err)?;
    for r in rows {
        items.push(ComplianceItem {
            kind: ItemKind::OffboardingTask,
            severity: severity_for_due(r.due_on, today),
            worker_id: Some(r.worker_id),
            worker_name: Some(person(
                r.preferred_name,
                &r.legal_first_name,
                &r.legal_last_name,
            )),
            due_date: Some(r.due_on),
            title: format!("Offboarding: {}", r.title),
            link: format!("/offboarding/{}", r.offboarding_id),
        });
    }
    Ok(())
}

// ---------- public services ----------

/// The compliance dashboard for the caller's organization, judged on `today`. Needs
/// `OnboardingRead` or `ReportsRead`. Items come back sorted, overdue first.
pub async fn report(store: &Store, actor: &Actor, today: NaiveDate) -> Result<ComplianceReport> {
    require_read(actor)?;
    let mut conn = store.pool.acquire().await.map_err(db_err)?;
    let items = collect(&mut conn, store, actor.organization_id, today).await?;
    Ok(build_report(items))
}

/// Sends the daily digest to everyone with `OnboardingManage` when the organization has overdue
/// items. At most one digest per organization per day (tracked by the digest notifications).
/// System job, no actor. Returns the number of people notified (0 when there is nothing overdue or
/// a digest already went out today).
pub async fn send_digest(store: &Store, organization_id: Uuid, today: NaiveDate) -> Result<usize> {
    let items = {
        let mut conn = store.pool.acquire().await.map_err(db_err)?;
        collect(&mut conn, store, organization_id, today).await?
    };
    let c = counts(&items);
    if c.overdue == 0 {
        return Ok(0);
    }
    let mut tx = store.begin().await?;
    let sent: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM notifications
         WHERE organization_id = ? AND kind = ? AND substr(created_at, 1, 10) = ?",
    )
    .bind(organization_id)
    .bind(DIGEST_KIND)
    .bind(today.format("%Y-%m-%d").to_string())
    .fetch_one(&mut *tx)
    .await
    .map_err(db_err)?;
    if sent > 0 {
        tx.rollback().await.map_err(db_err)?;
        return Ok(0);
    }
    let holders = holder_count(&mut tx, organization_id).await?;
    notify_permission_holders(
        &mut tx,
        organization_id,
        Permission::OnboardingManage,
        DIGEST_KIND,
        "Compliance: overdue items",
        &format!(
            "{} overdue and {} due soon. Open the compliance dashboard.",
            c.overdue, c.due_soon
        ),
        Some(DASHBOARD_LINK),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(holders)
}

/// Active users in the organization whose roles grant `OnboardingManage` (the digest recipients).
async fn holder_count(tx: &mut crate::db::Tx, organization_id: Uuid) -> Result<usize> {
    let rows: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT u.id, r.role FROM users u JOIN user_roles r ON r.user_id = u.id
         WHERE u.organization_id = ? AND u.active = 1",
    )
    .bind(organization_id)
    .fetch_all(&mut **tx)
    .await
    .map_err(db_err)?;
    let granted = Permission::OnboardingManage.granted_to();
    let users: HashSet<Uuid> = rows
        .into_iter()
        .filter(|(_, role)| AccessRole::parse(role).is_some_and(|r| granted.contains(&r)))
        .map(|(id, _)| id)
        .collect();
    Ok(users.len())
}

#[cfg(test)]
mod tests {
    use chrono::{Duration, Utc};
    use hrms_core::auth::AccessRole;
    use hrms_core::ids::new_id;
    use hrms_core::workers::NewWorker;
    use serde_json::json;

    use super::*;
    use crate::onboarding::generate_checklist;
    use crate::testing::{actor_with, bootstrap, setup};
    use crate::users::authenticate;
    use crate::{organization, workers};

    /// Today in UTC. The digest dedupes on the real clock, so tests use the real date.
    fn today() -> NaiveDate {
        Utc::now().date_naive()
    }

    async fn employer_and_location(store: &Store, actor: &Actor) -> (Uuid, Uuid) {
        let address =
            json!({"line1": "1 Main St", "city": "Orlando", "state": "FL", "postal_code": "32801"});
        let e = organization::create_legal_employer(
            store,
            actor,
            serde_json::from_value(json!({
                "name": format!("Studio {}", new_id()),
                "ein": format!("12-{:07}", new_id().as_u128() % 10_000_000),
                "address": address
            }))
            .unwrap(),
        )
        .await
        .unwrap();
        let l = organization::create_work_location(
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

    async fn employee(store: &Store, actor: &Actor, employer: Uuid, location: Uuid) -> Uuid {
        let input: NewWorker = serde_json::from_value(json!({
            "legal_first_name": "Ana",
            "legal_last_name": format!("Diaz{}", new_id()),
            "email": format!("{}@test.dev", new_id()),
            "worker_type": "employee",
            "flsa_status": "non_exempt",
            "legal_employer_id": employer,
            "home_location_id": location,
            "address": {"line1": "9 Oak", "city": "Orlando", "state": "FL", "postal_code": "32801"}
        }))
        .unwrap();
        workers::create_worker(store, actor, input)
            .await
            .unwrap()
            .id
    }

    fn items_of(report: &ComplianceReport, kind: ItemKind) -> Vec<&ComplianceItem> {
        report.items.iter().filter(|i| i.kind == kind).collect()
    }

    /// One item of every kind, across three workers and one offboarding, judged on today.
    /// Returns (report, worker A id, worker B id).
    async fn fixture(store: &Store, owner: &Actor) -> (ComplianceReport, Uuid, Uuid) {
        let today = today();
        let (employer, location) = employer_and_location(store, owner).await;
        // Worker A: started ten days ago, so Section 1 is missing and Section 2 is overdue.
        let a = employee(store, owner, employer, location).await;
        generate_checklist(store, owner, a, today - Duration::days(10))
            .await
            .unwrap();
        // E-Verify case, open and due tomorrow.
        let checklist: (Uuid,) = sqlx::query_as(
            "SELECT id FROM onboarding_checklists WHERE worker_id = ? AND status = 'open'",
        )
        .bind(a)
        .fetch_one(&store.pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO onboarding_tasks (id, organization_id, checklist_id, worker_id, position, key, title,
                kind, assignee, required, due_date, status, created_at, updated_at)
             VALUES (?, ?, ?, ?, 99, 'everify', 'E-Verify case', 'employer', 'employer', 1, ?, 'open', ?, ?)",
        )
        .bind(new_id())
        .bind(owner.organization_id)
        .bind(checklist.0)
        .bind(a)
        .bind(today + Duration::days(1))
        .bind(Utc::now())
        .bind(Utc::now())
        .execute(&store.pool)
        .await
        .unwrap();

        // Worker B: Section 1 done with work authorization expiring in 20 days.
        let b = employee(store, owner, employer, location).await;
        generate_checklist(store, owner, b, today).await.unwrap();
        let answers = store
            .crypto
            .encrypt_str(
                &json!({ "work_authorization_expires": (today + Duration::days(20)).format("%Y-%m-%d").to_string() })
                    .to_string(),
            )
            .unwrap();
        sqlx::query(
            "UPDATE onboarding_tasks SET status = 'done', data_enc = ?, completed_at = ?
             WHERE worker_id = ? AND key = 'i9_section1'",
        )
        .bind(answers)
        .bind(Utc::now())
        .bind(b)
        .execute(&store.pool)
        .await
        .unwrap();

        // Worker A: certification expired five days ago.
        let item = new_id();
        sqlx::query(
            "INSERT INTO training_items (id, organization_id, name, kind, required_for_role_ids, active, created_at, updated_at)
             VALUES (?, ?, 'Forklift', 'certification', '[]', 1, ?, ?)",
        )
        .bind(item)
        .bind(owner.organization_id)
        .bind(Utc::now())
        .bind(Utc::now())
        .execute(&store.pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO training_records (id, organization_id, worker_id, item_id, completed_on, expires_on, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(new_id())
        .bind(owner.organization_id)
        .bind(a)
        .bind(item)
        .bind(today - Duration::days(365))
        .bind(today - Duration::days(5))
        .bind(Utc::now())
        .execute(&store.pool)
        .await
        .unwrap();

        // Worker A: certificate of insurance expiring in ten days.
        sqlx::query(
            "INSERT INTO documents (id, organization_id, worker_id, category, title, filename, content_type,
                size_bytes, sha256, expires_on, uploaded_by, created_at)
             VALUES (?, ?, ?, 'certificate_of_insurance', 'COI 2026', 'coi.pdf', 'application/pdf', 10, 'x', ?, ?, ?)",
        )
        .bind(new_id())
        .bind(owner.organization_id)
        .bind(a)
        .bind(today + Duration::days(10))
        .bind(owner.user_id)
        .bind(Utc::now())
        .execute(&store.pool)
        .await
        .unwrap();

        // Required policy published 20 days ago, unacknowledged by everyone (A, B and C).
        sqlx::query(
            "INSERT INTO policies (id, organization_id, title, body, version, status, worker_types,
                required_at_onboarding, requires_signature, published_at, created_by, created_at, updated_at)
             VALUES (?, ?, 'Code of conduct', 'Be kind', 1, 'published', '[\"employee\",\"contractor\"]', 1, 0, ?, ?, ?, ?)",
        )
        .bind(new_id())
        .bind(owner.organization_id)
        .bind(Utc::now() - Duration::days(20))
        .bind(owner.user_id)
        .bind(Utc::now())
        .bind(Utc::now())
        .execute(&store.pool)
        .await
        .unwrap();

        // Worker C: open offboarding with a separation notice due two days ago.
        let c = employee(store, owner, employer, location).await;
        let off = new_id();
        sqlx::query(
            "INSERT INTO offboardings (id, organization_id, worker_id, separation, reason, last_day, status, created_by, created_at)
             VALUES (?, ?, ?, 'involuntary', 'Test', ?, 'open', ?, ?)",
        )
        .bind(off)
        .bind(owner.organization_id)
        .bind(c)
        .bind(today + Duration::days(30))
        .bind(owner.user_id)
        .bind(Utc::now())
        .execute(&store.pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO offboarding_tasks (id, organization_id, offboarding_id, key, title, assignee, due_on, status, position)
             VALUES (?, ?, ?, 'separation_notice', 'Georgia separation notice', 'employer', ?, 'open', 1)",
        )
        .bind(new_id())
        .bind(owner.organization_id)
        .bind(off)
        .bind(today - Duration::days(2))
        .execute(&store.pool)
        .await
        .unwrap();

        let r = report(store, owner, today).await.unwrap();
        (r, a, b)
    }

    #[tokio::test]
    async fn fixture_has_one_item_of_each_kind() {
        let (store, owner) = setup().await;
        let (r, a, b) = fixture(&store, &owner).await;
        let today = today();

        let s1 = items_of(&r, ItemKind::I9Section1Missing);
        assert_eq!(s1.len(), 1);
        assert_eq!(s1[0].worker_id, Some(a));
        assert_eq!(s1[0].severity, Severity::Overdue);

        // Worker A's Section 2 is overdue; worker B (started today) has one due in three business days.
        let s2 = items_of(&r, ItemKind::I9Section2);
        assert_eq!(s2.len(), 2);
        let s2_a: Vec<_> = s2.iter().filter(|i| i.worker_id == Some(a)).collect();
        assert_eq!(s2_a.len(), 1);
        assert_eq!(s2_a[0].severity, Severity::Overdue);
        let s2_b: Vec<_> = s2.iter().filter(|i| i.worker_id == Some(b)).collect();
        assert_eq!(s2_b[0].severity, Severity::DueSoon);

        assert_eq!(items_of(&r, ItemKind::NewHireReport).len(), 2);

        let ev = items_of(&r, ItemKind::Everify);
        assert_eq!(ev.len(), 1);
        assert_eq!(ev[0].severity, Severity::DueSoon);

        let wa = items_of(&r, ItemKind::WorkAuthorizationExpiring);
        assert_eq!(wa.len(), 1);
        assert_eq!(wa[0].worker_id, Some(b));
        assert_eq!(wa[0].due_date, Some(today + Duration::days(20)));
        assert_eq!(wa[0].severity, Severity::DueSoon);
        // The item shows the date only; the answer JSON never reaches the item.
        assert!(
            !serde_json::to_string(wa[0])
                .unwrap()
                .contains("work_authorization_expires")
        );

        let cert = items_of(&r, ItemKind::CertificationExpiring);
        assert_eq!(cert.len(), 1);
        assert_eq!(cert[0].title, "Forklift");
        assert_eq!(cert[0].severity, Severity::Overdue);

        let pol = items_of(&r, ItemKind::PolicyUnacknowledged);
        assert_eq!(
            pol.len(),
            3,
            "owner-created workers A, B and C are all applicable"
        );
        assert!(pol.iter().all(|i| i.severity == Severity::Overdue));

        let doc = items_of(&r, ItemKind::DocumentExpiring);
        assert_eq!(doc.len(), 1);
        assert_eq!(doc[0].severity, Severity::DueSoon);

        let off = items_of(&r, ItemKind::OffboardingTask);
        assert_eq!(off.len(), 1);
        assert_eq!(off[0].severity, Severity::Overdue);
        assert_eq!(off[0].title, "Offboarding: Georgia separation notice");
    }

    #[tokio::test]
    async fn items_sort_overdue_first_then_by_date_and_counts_match() {
        let (store, owner) = setup().await;
        let (r, _, _) = fixture(&store, &owner).await;
        let severities: Vec<Severity> = r.items.iter().map(|i| i.severity).collect();
        let mut sorted = severities.clone();
        sorted.sort();
        assert_eq!(
            severities, sorted,
            "overdue first, then due soon, then info"
        );

        let overdue = r.items.iter().filter(|i| i.severity == Severity::Overdue);
        let mut dates: Vec<Option<NaiveDate>> = overdue.map(|i| i.due_date).collect();
        let before = dates.clone();
        dates.sort();
        assert_eq!(before, dates, "overdue items sorted by date");

        // Overdue: I-9 S1, I-9 S2, certification, three unacknowledged policies, offboarding task.
        // Due soon: E-Verify, work authorization, certificate of insurance, and worker B's Section 2.
        // The FL new-hire reports are due in 10 days (worker A) and 20 days (B), so they are info.
        assert_eq!(r.counts.overdue, 7);
        assert_eq!(r.counts.due_soon, 4);
        let nh = items_of(&r, ItemKind::NewHireReport);
        assert!(nh.iter().all(|i| i.severity == Severity::Info));
    }

    #[tokio::test]
    async fn digest_once_per_day_and_only_with_overdue_items() {
        let (store, owner) = setup().await;
        let today = today();
        // Nothing yet: no overdue items, so nothing is sent.
        assert_eq!(
            send_digest(&store, owner.organization_id, today)
                .await
                .unwrap(),
            0
        );

        fixture(&store, &owner).await;
        // The owner holds OnboardingManage: one recipient.
        assert_eq!(
            send_digest(&store, owner.organization_id, today)
                .await
                .unwrap(),
            1
        );
        // Same day again: nothing more.
        assert_eq!(
            send_digest(&store, owner.organization_id, today)
                .await
                .unwrap(),
            0
        );

        let (n,): (i64,) = sqlx::query_as(
            "SELECT COUNT(*) FROM notifications WHERE organization_id = ? AND kind = 'compliance_digest'",
        )
        .bind(owner.organization_id)
        .fetch_one(&store.pool)
        .await
        .unwrap();
        assert_eq!(n, 1);
    }

    #[tokio::test]
    async fn digest_skips_people_without_onboarding_manage() {
        let (store, owner) = setup().await;
        fixture(&store, &owner).await;
        let _manager = actor_with(&store, &owner, &[AccessRole::Manager]).await;
        // Only the owner can manage onboarding; the manager is not notified.
        assert_eq!(
            send_digest(&store, owner.organization_id, today())
                .await
                .unwrap(),
            1
        );
    }

    #[tokio::test]
    async fn permissions_and_other_org_invisible() {
        let (store, owner) = setup().await;
        fixture(&store, &owner).await;
        let today = today();

        let employee = actor_with(&store, &owner, &[AccessRole::Employee]).await;
        let err = report(&store, &employee, today).await.unwrap_err();
        assert!(matches!(err, Error::Forbidden(_)), "{err:?}");

        let accountant = actor_with(&store, &owner, &[AccessRole::Accountant]).await;
        assert!(report(&store, &accountant, today).await.is_ok());

        let manager = actor_with(&store, &owner, &[AccessRole::Manager]).await;
        assert!(report(&store, &manager, today).await.is_ok());

        let other = bootstrap(&store).await;
        let other_actor = authenticate(&store, &other.token).await.unwrap();
        let r = report(&store, &other_actor, today).await.unwrap();
        assert!(r.items.is_empty());
        assert_eq!(r.counts, Counts::default());
    }
}
