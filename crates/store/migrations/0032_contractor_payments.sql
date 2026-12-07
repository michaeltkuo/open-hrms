-- WP-407: contractor payments (PRL-5). A payment is what a legal employer paid a contractor. Work log and
-- event ids are plain BLOBs (work_logs is WP-308; events belong to WP-302): no foreign keys into other
-- v0.3-v0.5 tables (see v0.3-v0.5-design.md rule 2). The id lists are JSON arrays in TEXT columns.

CREATE TABLE contractor_payments (
    id                BLOB PRIMARY KEY,
    organization_id   BLOB NOT NULL REFERENCES organizations(id),
    worker_id         BLOB NOT NULL REFERENCES workers(id),
    legal_employer_id BLOB NOT NULL REFERENCES legal_employers(id),
    paid_on           TEXT NOT NULL,
    amount_cents      INTEGER NOT NULL CHECK (amount_cents BETWEEN 1 AND 100000000),
    method            TEXT NOT NULL CHECK (method IN ('ach', 'check', 'card', 'cash', 'other')),
    reference         TEXT,
    memo              TEXT,
    work_log_ids      TEXT NOT NULL DEFAULT '[]',
    event_ids         TEXT NOT NULL DEFAULT '[]',
    reportable_1099   INTEGER NOT NULL DEFAULT 1,
    voided            INTEGER NOT NULL DEFAULT 0,
    void_reason       TEXT,
    created_by        BLOB NOT NULL REFERENCES users(id),
    created_at        TEXT NOT NULL,
    updated_at        TEXT NOT NULL
);
CREATE INDEX contractor_payments_org_worker ON contractor_payments (organization_id, worker_id, paid_on);
CREATE INDEX contractor_payments_org_employer ON contractor_payments (organization_id, legal_employer_id, paid_on);
