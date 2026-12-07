//! E-signature records (WP-204). Shape follows the reference slice in `organization.rs`.
//! Signatures are append-only: no update or delete functions exist.
use chrono::{DateTime, Utc};
use hrms_core::auth::{Actor, Permission};
use hrms_core::ids::new_id;
use hrms_core::signatures::*;
use hrms_core::{Error, Result};
use uuid::Uuid;

use crate::Store;
use crate::audit;
use crate::db::{Tx, db_err, now};

const SIGNATURE: &str = "signature";

#[derive(sqlx::FromRow)]
struct SignatureRow {
    id: Uuid,
    organization_id: Uuid,
    subject_type: String,
    subject_id: Uuid,
    signer_user_id: Option<Uuid>,
    signer_name: String,
    signer_email: Option<String>,
    typed_name: String,
    consent_text: String,
    ip: String,
    user_agent: String,
    document_title: String,
    document_sha256: String,
    signed_at: DateTime<Utc>,
    created_at: DateTime<Utc>,
}

impl From<SignatureRow> for Signature {
    fn from(r: SignatureRow) -> Self {
        Signature {
            id: r.id,
            organization_id: r.organization_id,
            subject_type: r.subject_type,
            subject_id: r.subject_id,
            signer_user_id: r.signer_user_id,
            signer_name: r.signer_name,
            signer_email: r.signer_email,
            typed_name: r.typed_name,
            consent_text: r.consent_text,
            ip: r.ip,
            user_agent: r.user_agent,
            document_title: r.document_title,
            document_sha256: r.document_sha256,
            signed_at: r.signed_at,
            created_at: r.created_at,
        }
    }
}

const SIGNATURE_COLS: &str = "id, organization_id, subject_type, subject_id, signer_user_id, signer_name, signer_email, typed_name, consent_text, ip, user_agent, document_title, document_sha256, signed_at, created_at";

/// Everything needed to record one signature. The caller supplies the document bytes;
/// they are hashed here and not stored.
pub struct SignatureRecord {
    pub organization_id: Uuid,
    pub subject_type: &'static str,
    pub subject_id: Uuid,
    pub signer_user_id: Option<Uuid>,
    /// The expected legal name the typed name must match.
    pub signer_name: String,
    pub signer_email: Option<String>,
    pub input: SignInput,
    pub ip: String,
    pub user_agent: String,
    pub document_title: String,
    pub document: Vec<u8>,
}

/// Validates, hashes the document, inserts the signature and audits it as `actor`
/// (action `sign`). The audit entry holds the record but not the document bytes.
/// No permission check: the caller decides whether the signing is allowed.
pub async fn record_signature_in_tx(
    tx: &mut Tx,
    actor: &Actor,
    rec: SignatureRecord,
) -> Result<Signature> {
    if rec.organization_id != actor.organization_id {
        return Err(Error::Forbidden(
            "signature organization must be the actor's organization".into(),
        ));
    }
    validate_sign(&rec.input, &rec.signer_name)?;
    let t = now();
    let sig = Signature {
        id: new_id(),
        organization_id: actor.organization_id,
        subject_type: rec.subject_type.to_string(),
        subject_id: rec.subject_id,
        signer_user_id: rec.signer_user_id,
        signer_name: rec.signer_name,
        signer_email: rec.signer_email,
        typed_name: rec.input.typed_name.trim().to_string(),
        consent_text: CONSENT_TEXT.to_string(),
        ip: rec.ip,
        user_agent: rec.user_agent,
        document_title: rec.document_title,
        document_sha256: sha256_hex(&rec.document),
        signed_at: t,
        created_at: t,
    };
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "INSERT INTO signatures ({SIGNATURE_COLS}) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"
    )))
    .bind(sig.id)
    .bind(sig.organization_id)
    .bind(&sig.subject_type)
    .bind(sig.subject_id)
    .bind(sig.signer_user_id)
    .bind(&sig.signer_name)
    .bind(&sig.signer_email)
    .bind(&sig.typed_name)
    .bind(&sig.consent_text)
    .bind(&sig.ip)
    .bind(&sig.user_agent)
    .bind(&sig.document_title)
    .bind(&sig.document_sha256)
    .bind(sig.signed_at)
    .bind(sig.created_at)
    .execute(&mut **tx)
    .await
    .map_err(db_err)?;
    audit::record(
        tx,
        actor,
        "sign",
        SIGNATURE,
        sig.id,
        None::<&()>,
        Some(&sig),
    )
    .await?;
    Ok(sig)
}

/// Loads one signature. Allowed for holders of `DocumentsRead` and for the signer
/// themself (`signer_user_id == actor.user_id`). Other organizations get `NotFound`.
pub async fn get_signature(store: &Store, actor: &Actor, id: Uuid) -> Result<Signature> {
    let sig: Signature = sqlx::query_as::<_, SignatureRow>(sqlx::AssertSqlSafe(format!(
        "SELECT {SIGNATURE_COLS} FROM signatures WHERE organization_id = ? AND id = ?"
    )))
    .bind(actor.organization_id)
    .bind(id)
    .fetch_optional(&store.pool)
    .await
    .map_err(db_err)?
    .map(Into::into)
    .ok_or(Error::NotFound(SIGNATURE))?;
    let is_signer = sig.signer_user_id == Some(actor.user_id);
    if !is_signer {
        actor.require(Permission::DocumentsRead)?;
    }
    Ok(sig)
}

/// True when the SHA-256 of `document` equals the hash stored on `sig`.
pub fn verify(sig: &Signature, document: &[u8]) -> bool {
    sha256_hex(document) == sig.document_sha256
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audit::{AuditQuery, list as audit_list};
    use crate::testing::{actor_with, setup};
    use hrms_core::auth::AccessRole;

    fn record(org: Uuid, signer: Option<Uuid>, name: &str, doc: &[u8]) -> SignatureRecord {
        SignatureRecord {
            organization_id: org,
            subject_type: "offer",
            subject_id: new_id(),
            signer_user_id: signer,
            signer_name: "Ada Lovelace".into(),
            signer_email: Some("ada@example.com".into()),
            input: SignInput {
                typed_name: name.into(),
                consent: true,
            },
            ip: "203.0.113.7".into(),
            user_agent: "test".into(),
            document_title: "Offer letter".into(),
            document: doc.to_vec(),
        }
    }

    async fn sign(store: &Store, actor: &Actor, rec: SignatureRecord) -> Result<Signature> {
        let mut tx = store.begin().await?;
        let sig = record_signature_in_tx(&mut tx, actor, rec).await?;
        tx.commit().await.map_err(db_err)?;
        Ok(sig)
    }

    #[tokio::test]
    async fn record_then_get_with_audit() {
        let (store, owner) = setup().await;
        let sig = sign(
            &store,
            &owner,
            record(owner.organization_id, None, "Ada Lovelace", b"PAYLOAD-7f3a"),
        )
        .await
        .unwrap();
        assert_eq!(sig.document_sha256, sha256_hex(b"PAYLOAD-7f3a"));
        assert_eq!(sig.consent_text, CONSENT_TEXT);
        assert_eq!(get_signature(&store, &owner, sig.id).await.unwrap(), sig);

        let log = audit_list(
            &store,
            &owner,
            &AuditQuery {
                entity_id: Some(sig.id),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(log.len(), 1);
        assert_eq!(log[0].action, "sign");
        // The document bytes are hashed, never written to the audit log.
        let after = log[0].after_json.clone().unwrap_or_default();
        assert!(!after.contains("PAYLOAD-7f3a"));
    }

    #[tokio::test]
    async fn signing_validates_the_name() {
        let (store, owner) = setup().await;
        let r = sign(
            &store,
            &owner,
            record(owner.organization_id, None, "Ada Byron", b"letter"),
        )
        .await;
        assert!(matches!(r, Err(Error::Validation(_))));
    }

    #[tokio::test]
    async fn other_organization_is_invisible() {
        let (store, owner) = setup().await;
        let sig = sign(
            &store,
            &owner,
            record(owner.organization_id, None, "Ada Lovelace", b"letter"),
        )
        .await
        .unwrap();
        let other = Actor {
            organization_id: new_id(),
            ..owner.clone()
        };
        assert!(matches!(
            get_signature(&store, &other, sig.id).await,
            Err(Error::NotFound(_))
        ));
    }

    #[tokio::test]
    async fn signer_reads_own_and_others_are_refused() {
        let (store, owner) = setup().await;
        let signer = actor_with(&store, &owner, &[AccessRole::Employee]).await;
        let sig = sign(
            &store,
            &owner,
            record(
                owner.organization_id,
                Some(signer.user_id),
                "Ada Lovelace",
                b"letter",
            ),
        )
        .await
        .unwrap();
        assert_eq!(get_signature(&store, &signer, sig.id).await.unwrap(), sig);

        let stranger = actor_with(&store, &owner, &[AccessRole::Employee]).await;
        assert!(matches!(
            get_signature(&store, &stranger, sig.id).await,
            Err(Error::Forbidden(_))
        ));
    }

    #[tokio::test]
    async fn verify_detects_changed_document() {
        let (store, owner) = setup().await;
        let sig = sign(
            &store,
            &owner,
            record(owner.organization_id, None, "Ada Lovelace", b"letter"),
        )
        .await
        .unwrap();
        assert!(verify(&sig, b"letter"));
        assert!(!verify(&sig, b"letter!"));
    }
}
