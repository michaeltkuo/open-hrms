//! WP-206: document store with confidential files (PRD DOC-1..8).
//! Metadata lives in `documents`; the bytes are encrypted with `store.crypto` and written to
//! `store.files_dir/<org id>/<doc id>.bin`. Access rules are in `check_read` and `check_write`.
use std::path::PathBuf;

use chrono::{DateTime, NaiveDate, Utc};
use hrms_core::auth::{Actor, Permission};
use hrms_core::documents::*;
use hrms_core::ids::new_id;
use hrms_core::{Error, FieldError, Result};
use serde_json::json;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::Store;
use crate::audit;
use crate::db::{Tx, db_err, now};

const ENTITY: &str = "document";

/// Categories a worker may upload for themselves (self-service).
const SELF_CATEGORIES: &[DocumentCategory] = &[
    DocumentCategory::TaxForm,
    DocumentCategory::I9,
    DocumentCategory::Identity,
    DocumentCategory::CertificateOfInsurance,
    DocumentCategory::BusinessLicense,
    DocumentCategory::Certification,
    DocumentCategory::Other,
];

#[derive(sqlx::FromRow)]
struct DocumentRow {
    id: Uuid,
    organization_id: Uuid,
    worker_id: Option<Uuid>,
    category: String,
    title: String,
    filename: String,
    content_type: String,
    size_bytes: i64,
    sha256: String,
    confidential: bool,
    expires_on: Option<NaiveDate>,
    signature_id: Option<Uuid>,
    uploaded_by: Uuid,
    archived_at: Option<DateTime<Utc>>,
    created_at: DateTime<Utc>,
}

const DOC_COLS: &str = "id, organization_id, worker_id, category, title, filename, content_type, size_bytes, sha256, confidential, expires_on, signature_id, uploaded_by, archived_at, created_at";

fn to_document(r: DocumentRow) -> Result<Document> {
    let category = DocumentCategory::parse(&r.category)
        .ok_or_else(|| Error::internal("unknown document category in database"))?;
    Ok(Document {
        id: r.id,
        organization_id: r.organization_id,
        worker_id: r.worker_id,
        category,
        title: r.title,
        filename: r.filename,
        content_type: r.content_type,
        size_bytes: r.size_bytes,
        sha256: r.sha256,
        confidential: r.confidential,
        expires_on: r.expires_on,
        signature_id: r.signature_id,
        uploaded_by: r.uploaded_by,
        archived_at: r.archived_at,
        created_at: r.created_at,
    })
}

/// True when the actor is a person acting on their own worker record.
fn is_self(actor: &Actor, worker_id: Option<Uuid>) -> bool {
    actor.is_human() && worker_id.is_some_and(|w| actor.is_self(w))
}

/// Read rule: self, or `DocumentsRead` (plus `ConfidentialAccess` for confidential files).
fn check_read(actor: &Actor, d: &Document) -> Result<()> {
    if is_self(actor, d.worker_id) {
        return Ok(());
    }
    actor.require(Permission::DocumentsRead)?;
    if d.confidential {
        actor.require(Permission::ConfidentialAccess)?;
    }
    Ok(())
}

/// Upload rule: a worker's own self-service categories, or `DocumentsWrite`.
/// Confidential uploads by other people also need `ConfidentialAccess`.
fn check_write(
    actor: &Actor,
    worker_id: Option<Uuid>,
    category: DocumentCategory,
    confidential: bool,
) -> Result<()> {
    if is_self(actor, worker_id) && SELF_CATEGORIES.contains(&category) {
        return Ok(());
    }
    actor.require(Permission::DocumentsWrite)?;
    if confidential {
        actor.require(Permission::ConfidentialAccess)?;
    }
    Ok(())
}

fn can_see(actor: &Actor, d: &Document) -> bool {
    check_read(actor, d).is_ok()
}

fn file_path(store: &Store, organization_id: Uuid, id: Uuid) -> PathBuf {
    store
        .files_dir
        .join(organization_id.to_string())
        .join(format!("{id}.bin"))
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

async fn worker_exists(tx: &mut Tx, organization_id: Uuid, worker_id: Uuid) -> Result<bool> {
    let n: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM workers WHERE organization_id = ? AND id = ?")
            .bind(organization_id)
            .bind(worker_id)
            .fetch_one(&mut **tx)
            .await
            .map_err(db_err)?;
    Ok(n > 0)
}

async fn signature_exists(tx: &mut Tx, organization_id: Uuid, signature_id: Uuid) -> Result<bool> {
    let n: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM signatures WHERE organization_id = ? AND id = ?")
            .bind(organization_id)
            .bind(signature_id)
            .fetch_one(&mut **tx)
            .await
            .map_err(db_err)?;
    Ok(n > 0)
}

/// The fields of a new document, after the caller has decided who may write it.
struct DocMeta<'a> {
    worker_id: Option<Uuid>,
    category: DocumentCategory,
    title: &'a str,
    filename: &'a str,
    content_type: &'a str,
    confidential: bool,
    expires_on: Option<NaiveDate>,
    signature_id: Option<Uuid>,
}

/// Writes the encrypted file, then the row and its audit entry in `tx`.
/// If the row cannot be written, the file is removed again.
async fn insert_in_tx(
    store: &Store,
    tx: &mut Tx,
    actor: &Actor,
    m: DocMeta<'_>,
    bytes: &[u8],
) -> Result<Document> {
    check_write(actor, m.worker_id, m.category, m.confidential)?;
    validate_document_meta(m.title, m.filename, m.content_type, bytes.len())?;
    if let Some(w) = m.worker_id
        && !worker_exists(tx, actor.organization_id, w).await?
    {
        return Err(Error::Validation(vec![FieldError::new(
            "worker_id",
            "does not exist",
        )]));
    }
    if let Some(s) = m.signature_id
        && !signature_exists(tx, actor.organization_id, s).await?
    {
        return Err(Error::Validation(vec![FieldError::new(
            "signature_id",
            "does not exist",
        )]));
    }
    let doc = Document {
        id: new_id(),
        organization_id: actor.organization_id,
        worker_id: m.worker_id,
        category: m.category,
        title: m.title.trim().to_string(),
        filename: m.filename.to_string(),
        content_type: m.content_type.to_string(),
        size_bytes: bytes.len() as i64,
        sha256: sha256_hex(bytes),
        confidential: m.confidential,
        expires_on: m.expires_on,
        signature_id: m.signature_id,
        uploaded_by: actor.user_id,
        archived_at: None,
        created_at: now(),
    };

    let path = file_path(store, doc.organization_id, doc.id);
    let ciphertext = store.crypto.encrypt(bytes)?;
    if let Some(dir) = path.parent() {
        tokio::fs::create_dir_all(dir)
            .await
            .map_err(Error::internal)?;
    }
    tokio::fs::write(&path, &ciphertext)
        .await
        .map_err(Error::internal)?;

    let written = write_row(tx, actor, &doc).await;
    if let Err(e) = written {
        let _ = tokio::fs::remove_file(&path).await;
        return Err(e);
    }
    Ok(doc)
}

async fn write_row(tx: &mut Tx, actor: &Actor, doc: &Document) -> Result<()> {
    sqlx::query(
        "INSERT INTO documents (id, organization_id, worker_id, category, title, filename, content_type,
         size_bytes, sha256, confidential, expires_on, signature_id, uploaded_by, archived_at, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(doc.id)
    .bind(doc.organization_id)
    .bind(doc.worker_id)
    .bind(doc.category.as_str())
    .bind(&doc.title)
    .bind(&doc.filename)
    .bind(&doc.content_type)
    .bind(doc.size_bytes)
    .bind(&doc.sha256)
    .bind(doc.confidential)
    .bind(doc.expires_on)
    .bind(doc.signature_id)
    .bind(doc.uploaded_by)
    .bind(doc.archived_at)
    .bind(doc.created_at)
    .execute(&mut **tx)
    .await
    .map_err(db_err)?;
    audit::record(tx, actor, "create", ENTITY, doc.id, None::<&()>, Some(doc)).await
}

/// Uploads a document from a request. Bytes are decoded and checked before anything is written.
pub async fn upload_document(store: &Store, actor: &Actor, input: NewDocument) -> Result<Document> {
    let confidential = is_confidential(&input);
    check_write(actor, input.worker_id, input.category, confidential)?;
    let bytes = validate_new_document(&input)?;
    let mut tx = store.begin().await?;
    let doc = insert_in_tx(
        store,
        &mut tx,
        actor,
        DocMeta {
            worker_id: input.worker_id,
            category: input.category,
            title: &input.title,
            filename: &input.filename,
            content_type: &input.content_type,
            confidential,
            expires_on: input.expires_on,
            signature_id: None,
        },
        &bytes,
    )
    .await?;
    if let Err(e) = tx.commit().await.map_err(db_err) {
        let _ = tokio::fs::remove_file(file_path(store, doc.organization_id, doc.id)).await;
        return Err(e);
    }
    Ok(doc)
}

/// For other modules (signed offer letters, policy copies): bytes already in hand, inside the
/// caller's transaction. `actor` is only used for `uploaded_by`, the access check and the audit row.
/// The file is written before the row, so a rolled-back caller leaves an orphan file behind.
#[allow(clippy::too_many_arguments)] // The signature is fixed by WP-206 for other modules.
pub async fn store_document_in_tx(
    store: &Store,
    tx: &mut Tx,
    actor: &Actor,
    worker_id: Option<Uuid>,
    category: DocumentCategory,
    title: &str,
    filename: &str,
    content_type: &str,
    bytes: &[u8],
    signature_id: Option<Uuid>,
) -> Result<Document> {
    insert_in_tx(
        store,
        tx,
        actor,
        DocMeta {
            worker_id,
            category,
            title,
            filename,
            content_type,
            confidential: category.always_confidential(),
            expires_on: None,
            signature_id,
        },
        bytes,
    )
    .await
}

/// Lists documents. Rows the actor may not see are left out, never reported as errors.
pub async fn list_documents(
    store: &Store,
    actor: &Actor,
    worker_id: Option<Uuid>,
    category: Option<DocumentCategory>,
    include_archived: bool,
) -> Result<Vec<Document>> {
    if !is_self(actor, worker_id) {
        actor.require(Permission::DocumentsRead)?;
    }
    let category = category.map(|c| c.as_str());
    let rows = sqlx::query_as::<_, DocumentRow>(
        "SELECT id, organization_id, worker_id, category, title, filename, content_type, size_bytes, sha256,
         confidential, expires_on, signature_id, uploaded_by, archived_at, created_at
         FROM documents
         WHERE organization_id = ?
           AND (? IS NULL OR worker_id = ?)
           AND (? IS NULL OR category = ?)
           AND (? OR archived_at IS NULL)
         ORDER BY created_at DESC, id DESC",
    )
    .bind(actor.organization_id)
    .bind(worker_id)
    .bind(worker_id)
    .bind(category)
    .bind(category)
    .bind(include_archived)
    .fetch_all(&store.pool)
    .await
    .map_err(db_err)?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        let d = to_document(r)?;
        if can_see(actor, &d) {
            out.push(d);
        }
    }
    Ok(out)
}

async fn load(store: &Store, actor: &Actor, id: Uuid) -> Result<Document> {
    sqlx::query_as::<_, DocumentRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {DOC_COLS} FROM documents WHERE organization_id = ? AND id = ?"
    )))
    .bind(actor.organization_id)
    .bind(id)
    .fetch_optional(&store.pool)
    .await
    .map_err(db_err)?
    .ok_or(Error::NotFound(ENTITY))
    .and_then(to_document)
}

/// Loads one document's metadata. Forbidden (not hidden) when the actor may not read it.
pub async fn get_document(store: &Store, actor: &Actor, id: Uuid) -> Result<Document> {
    let d = load(store, actor, id).await?;
    check_read(actor, &d)?;
    Ok(d)
}

/// Returns the metadata and the decrypted bytes. Verifies the checksum and audits the download.
pub async fn read_content(store: &Store, actor: &Actor, id: Uuid) -> Result<(Document, Vec<u8>)> {
    let d = get_document(store, actor, id).await?;
    let ciphertext = tokio::fs::read(file_path(store, d.organization_id, d.id))
        .await
        .map_err(Error::internal)?;
    let plain = store.crypto.decrypt(&ciphertext)?;
    if sha256_hex(&plain) != d.sha256 {
        return Err(Error::internal(
            "document content does not match its checksum",
        ));
    }
    let mut tx = store.begin().await?;
    let meta = json!({ "id": d.id, "title": d.title });
    audit::record(
        &mut tx,
        actor,
        "download",
        ENTITY,
        d.id,
        None::<&()>,
        Some(&meta),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok((d, plain))
}

/// Archives a document (it stays stored and auditable). Self-service never archives.
/// Idempotent: archiving an archived document returns it unchanged.
pub async fn archive_document(store: &Store, actor: &Actor, id: Uuid) -> Result<Document> {
    actor.require(Permission::DocumentsWrite)?;
    let before = load(store, actor, id).await?;
    if before.confidential {
        actor.require(Permission::ConfidentialAccess)?;
    }
    if before.archived_at.is_some() {
        return Ok(before);
    }
    let mut after = before.clone();
    after.archived_at = Some(now());
    let mut tx = store.begin().await?;
    sqlx::query("UPDATE documents SET archived_at = ? WHERE organization_id = ? AND id = ?")
        .bind(after.archived_at)
        .bind(actor.organization_id)
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(db_err)?;
    audit::record(
        &mut tx,
        actor,
        "archive",
        ENTITY,
        id,
        Some(&before),
        Some(&after),
    )
    .await?;
    tx.commit().await.map_err(db_err)?;
    Ok(after)
}

/// Active documents whose `expires_on` is on or before `today + within_days`.
/// Documents that have already expired are included, so they keep showing until renewed or archived.
pub async fn expiring_documents(
    store: &Store,
    actor: &Actor,
    within_days: i64,
    today: NaiveDate,
) -> Result<Vec<Document>> {
    actor.require(Permission::DocumentsRead)?;
    if !(0..=3650).contains(&within_days) {
        return Err(Error::Validation(vec![FieldError::new(
            "within_days",
            "must be between 0 and 3650",
        )]));
    }
    let cutoff = today + chrono::Duration::days(within_days);
    let rows = sqlx::query_as::<_, DocumentRow>(
        "SELECT id, organization_id, worker_id, category, title, filename, content_type, size_bytes, sha256,
         confidential, expires_on, signature_id, uploaded_by, archived_at, created_at
         FROM documents
         WHERE organization_id = ? AND archived_at IS NULL
           AND expires_on IS NOT NULL AND expires_on <= ?
         ORDER BY expires_on, id",
    )
    .bind(actor.organization_id)
    .bind(cutoff)
    .fetch_all(&store.pool)
    .await
    .map_err(db_err)?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        let d = to_document(r)?;
        if can_see(actor, &d) {
            out.push(d);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audit::{AuditQuery, list as audit_list};
    use crate::testing::setup;
    use crate::users::{NewUser, authenticate, create_token, create_user};
    use crate::{organization, workers};
    use hrms_core::auth::{AccessRole, ActorType};
    use hrms_core::organization::{Address, NewLegalEmployer};
    use hrms_core::workers::{FlsaStatus, NewWorker, WorkerStatus, WorkerType};

    fn today() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, 6).unwrap()
    }

    fn doc_input(category: DocumentCategory, worker_id: Option<Uuid>) -> NewDocument {
        NewDocument {
            worker_id,
            category,
            title: "Handbook 2026".into(),
            filename: "handbook.pdf".into(),
            content_type: "application/pdf".into(),
            content_base64: hrms_core::documents::encode_base64(b"hello world"),
            expires_on: None,
            confidential: false,
        }
    }

    async fn actor_with(store: &Store, owner: &Actor, roles: &[AccessRole]) -> Actor {
        let u = create_user(
            store,
            owner,
            NewUser {
                email: format!("{}@test.dev", new_id()),
                display_name: "Someone".into(),
                password: None,
                roles: roles.to_vec(),
                worker_id: None,
            },
        )
        .await
        .unwrap();
        let t = create_token(store, owner, u.id, "test", ActorType::User)
            .await
            .unwrap();
        authenticate(store, &t).await.unwrap()
    }

    /// A worker and a person signed in as that worker.
    async fn worker_with_login(
        store: &Store,
        owner: &Actor,
        employer: Uuid,
        first: &str,
    ) -> (Uuid, Actor) {
        let w = workers::create_worker(
            store,
            owner,
            NewWorker {
                legal_first_name: first.into(),
                legal_middle_name: None,
                legal_last_name: "Doe".into(),
                preferred_name: None,
                email: None,
                phone: None,
                address: None,
                custom_fields: Default::default(),
                worker_type: WorkerType::Employee,
                status: WorkerStatus::Candidate,
                legal_employer_id: employer,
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
            store,
            owner,
            NewUser {
                email: format!("{}@test.dev", new_id()),
                display_name: first.into(),
                password: None,
                roles: vec![AccessRole::Employee],
                worker_id: Some(w.id),
            },
        )
        .await
        .unwrap();
        let t = create_token(store, owner, u.id, "test", ActorType::User)
            .await
            .unwrap();
        (w.id, authenticate(store, &t).await.unwrap())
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

    fn denied<T: std::fmt::Debug>(r: Result<T>) {
        assert!(
            matches!(r, Err(Error::Forbidden(_))),
            "expected forbidden, got {r:?}"
        );
    }

    #[tokio::test]
    async fn upload_read_round_trip_is_encrypted_at_rest() {
        let (store, owner) = setup().await;
        let d = upload_document(&store, &owner, doc_input(DocumentCategory::Policy, None))
            .await
            .unwrap();
        assert_eq!(d.size_bytes, 11);
        assert!(!d.confidential);

        let (got, bytes) = read_content(&store, &owner, d.id).await.unwrap();
        assert_eq!(got, d);
        assert_eq!(bytes, b"hello world");

        let on_disk = std::fs::read(
            store
                .files_dir
                .join(owner.organization_id.to_string())
                .join(format!("{}.bin", d.id)),
        )
        .unwrap();
        assert_ne!(on_disk, b"hello world");
        assert!(!on_disk.windows(11).any(|w| w == b"hello world"));

        let log = audit_list(
            &store,
            &owner,
            &AuditQuery {
                entity_id: Some(d.id),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let actions: Vec<_> = log.iter().map(|l| l.action.as_str()).collect();
        assert_eq!(actions, ["download", "create"]);
    }

    #[tokio::test]
    async fn bad_uploads_write_nothing() {
        let (store, owner) = setup().await;
        let mut bad = doc_input(DocumentCategory::Policy, None);
        bad.content_base64 = "aGVsbG8".into();
        assert!(matches!(
            upload_document(&store, &owner, bad).await,
            Err(Error::Validation(_))
        ));
        let mut ghost = doc_input(DocumentCategory::TaxForm, Some(new_id()));
        ghost.title = "W-9".into();
        let Err(Error::Validation(errs)) = upload_document(&store, &owner, ghost).await else {
            panic!("unknown worker must be rejected")
        };
        assert_eq!(errs[0].field, "worker_id");
        assert!(
            list_documents(&store, &owner, None, None, true)
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn confidential_documents_hidden_from_payroll_admin() {
        let (store, owner) = setup().await;
        let payroll = actor_with(&store, &owner, &[AccessRole::PayrollAdmin]).await;
        let policy = upload_document(&store, &owner, doc_input(DocumentCategory::Policy, None))
            .await
            .unwrap();
        let i9 = upload_document(&store, &owner, doc_input(DocumentCategory::I9, None))
            .await
            .unwrap();
        assert!(i9.confidential);

        let visible = list_documents(&store, &payroll, None, None, false)
            .await
            .unwrap();
        assert_eq!(
            visible.iter().map(|d| d.id).collect::<Vec<_>>(),
            [policy.id]
        );
        denied(get_document(&store, &payroll, i9.id).await);
        denied(read_content(&store, &payroll, i9.id).await);

        let hr = actor_with(&store, &owner, &[AccessRole::HrAdmin]).await;
        assert!(read_content(&store, &hr, i9.id).await.is_ok());
    }

    #[tokio::test]
    async fn payroll_admin_cannot_upload_confidential() {
        let (store, owner) = setup().await;
        let payroll = actor_with(&store, &owner, &[AccessRole::PayrollAdmin]).await;
        denied(upload_document(&store, &payroll, doc_input(DocumentCategory::I9, None)).await);
        assert!(
            upload_document(&store, &payroll, doc_input(DocumentCategory::Policy, None))
                .await
                .is_ok()
        );
    }

    #[tokio::test]
    async fn employee_uploads_and_reads_own_i9_only() {
        let (store, owner) = setup().await;
        let emp = employer(&store, &owner).await;
        let (w1, emp1) = worker_with_login(&store, &owner, emp, "Ann").await;
        let (w2, _emp2) = worker_with_login(&store, &owner, emp, "Ben").await;

        let own = upload_document(&store, &emp1, doc_input(DocumentCategory::I9, Some(w1)))
            .await
            .unwrap();
        assert!(own.confidential);
        assert!(read_content(&store, &emp1, own.id).await.is_ok());
        assert_eq!(
            list_documents(&store, &emp1, Some(w1), None, false)
                .await
                .unwrap()
                .len(),
            1
        );

        denied(upload_document(&store, &emp1, doc_input(DocumentCategory::I9, Some(w2))).await);
        denied(list_documents(&store, &emp1, Some(w2), None, false).await);

        let other = upload_document(
            &store,
            &owner,
            doc_input(DocumentCategory::TaxForm, Some(w2)),
        )
        .await
        .unwrap();
        denied(get_document(&store, &emp1, other.id).await);
    }

    #[tokio::test]
    async fn employee_limits() {
        let (store, owner) = setup().await;
        let emp = employer(&store, &owner).await;
        let (w1, emp1) = worker_with_login(&store, &owner, emp, "Ann").await;

        // Policies are not a self-service category.
        denied(upload_document(&store, &emp1, doc_input(DocumentCategory::Policy, Some(w1))).await);
        // Self may not archive, even their own file.
        let own = upload_document(
            &store,
            &emp1,
            doc_input(DocumentCategory::TaxForm, Some(w1)),
        )
        .await
        .unwrap();
        denied(archive_document(&store, &emp1, own.id).await);
        // Organization-level files have no self rule.
        denied(upload_document(&store, &emp1, doc_input(DocumentCategory::TaxForm, None)).await);
    }

    #[tokio::test]
    async fn agent_cannot_read_confidential() {
        let (store, owner) = setup().await;
        let agent_token = create_token(&store, &owner, owner.user_id, "mcp", ActorType::Agent)
            .await
            .unwrap();
        let agent = authenticate(&store, &agent_token).await.unwrap();
        let policy = upload_document(&store, &owner, doc_input(DocumentCategory::Policy, None))
            .await
            .unwrap();
        let i9 = upload_document(&store, &owner, doc_input(DocumentCategory::I9, None))
            .await
            .unwrap();
        assert!(read_content(&store, &agent, policy.id).await.is_ok());
        denied(read_content(&store, &agent, i9.id).await);
        denied(get_document(&store, &agent, i9.id).await);
        assert_eq!(
            list_documents(&store, &agent, None, None, false)
                .await
                .unwrap()
                .iter()
                .map(|d| d.id)
                .collect::<Vec<_>>(),
            [policy.id]
        );
    }

    #[tokio::test]
    async fn other_organization_gets_not_found() {
        let (store, owner) = setup().await;
        let d = upload_document(&store, &owner, doc_input(DocumentCategory::Policy, None))
            .await
            .unwrap();
        let other = Actor {
            organization_id: new_id(),
            ..owner.clone()
        };
        assert!(matches!(
            get_document(&store, &other, d.id).await,
            Err(Error::NotFound(_))
        ));
        assert!(
            list_documents(&store, &other, None, None, true)
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn expiring_list_and_archive() {
        let (store, owner) = setup().await;
        let mut soon = doc_input(DocumentCategory::Certification, None);
        soon.expires_on = NaiveDate::from_ymd_opt(2026, 12, 20);
        let soon = upload_document(&store, &owner, soon).await.unwrap();
        let mut later = doc_input(DocumentCategory::Certification, None);
        later.expires_on = NaiveDate::from_ymd_opt(2027, 6, 1);
        upload_document(&store, &owner, later).await.unwrap();
        let mut old = doc_input(DocumentCategory::Certification, None);
        old.expires_on = NaiveDate::from_ymd_opt(2026, 1, 1);
        let old = upload_document(&store, &owner, old).await.unwrap();

        let list = expiring_documents(&store, &owner, 30, today())
            .await
            .unwrap();
        assert_eq!(
            list.iter().map(|d| d.id).collect::<Vec<_>>(),
            [old.id, soon.id]
        );
        assert!(matches!(
            expiring_documents(&store, &owner, -1, today()).await,
            Err(Error::Validation(_))
        ));

        let archived = archive_document(&store, &owner, soon.id).await.unwrap();
        assert!(archived.archived_at.is_some());
        assert_eq!(
            expiring_documents(&store, &owner, 30, today())
                .await
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            list_documents(&store, &owner, None, None, false)
                .await
                .unwrap()
                .len(),
            2
        );
        assert_eq!(
            list_documents(&store, &owner, None, None, true)
                .await
                .unwrap()
                .len(),
            3
        );
        // Archiving twice changes nothing.
        assert_eq!(
            archive_document(&store, &owner, soon.id).await.unwrap(),
            archived
        );
    }

    #[tokio::test]
    async fn store_in_tx_writes_with_caller_transaction() {
        let (store, owner) = setup().await;
        let mut tx = store.begin().await.unwrap();
        let d = store_document_in_tx(
            &store,
            &mut tx,
            &owner,
            None,
            DocumentCategory::OfferLetter,
            "Offer",
            "offer.pdf",
            "application/pdf",
            b"signed letter",
            None,
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        let (_, bytes) = read_content(&store, &owner, d.id).await.unwrap();
        assert_eq!(bytes, b"signed letter");
        assert_eq!(d.sha256, sha256_hex(b"signed letter"));
    }
}
