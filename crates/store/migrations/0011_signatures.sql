-- WP-204: e-signature records (OFR-5).
CREATE TABLE signatures (
    id              BLOB PRIMARY KEY,
    organization_id BLOB NOT NULL REFERENCES organizations(id),
    subject_type    TEXT NOT NULL,
    subject_id      BLOB NOT NULL,
    signer_user_id  BLOB,
    signer_name     TEXT NOT NULL,
    signer_email    TEXT,
    typed_name      TEXT NOT NULL,
    consent_text    TEXT NOT NULL,
    ip              TEXT NOT NULL,
    user_agent      TEXT NOT NULL,
    document_title  TEXT NOT NULL,
    document_sha256 TEXT NOT NULL,
    signed_at       TEXT NOT NULL,
    created_at      TEXT NOT NULL
);
CREATE INDEX signatures_subject ON signatures (organization_id, subject_type, subject_id);
