-- WP-206: document store. File bytes live encrypted under <data dir>/files/; this table holds metadata.
CREATE TABLE documents (
    id              BLOB PRIMARY KEY,
    organization_id BLOB NOT NULL REFERENCES organizations(id),
    worker_id       BLOB REFERENCES workers(id),
    category        TEXT NOT NULL CHECK (category IN ('offer_letter', 'contractor_agreement', 'tax_form', 'i9',
                                         'identity', 'certificate_of_insurance', 'business_license', 'policy',
                                         'medical', 'certification', 'other')),
    title           TEXT NOT NULL,
    filename        TEXT NOT NULL,
    content_type    TEXT NOT NULL,
    size_bytes      INTEGER NOT NULL,
    sha256          TEXT NOT NULL,
    confidential    INTEGER NOT NULL DEFAULT 0,
    expires_on      TEXT,
    signature_id    BLOB REFERENCES signatures(id),
    uploaded_by     BLOB NOT NULL,
    archived_at     TEXT,
    created_at      TEXT NOT NULL
);
CREATE INDEX documents_worker ON documents (organization_id, worker_id, category);
CREATE INDEX documents_expiry ON documents (organization_id, expires_on);
