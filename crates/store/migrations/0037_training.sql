-- WP-504: training items, completion records and assignments (TRN-1..3).
-- Proof files are documents (WP-206, category certification): documents is a v0.2 table, so a foreign key is fine.
-- No foreign keys into other v0.3-v0.5 tables; job role ids are checked in code.

CREATE TABLE training_items (
    id                      BLOB PRIMARY KEY,
    organization_id         BLOB NOT NULL REFERENCES organizations(id),
    name                    TEXT NOT NULL,
    kind                    TEXT NOT NULL CHECK (kind IN ('training', 'certification')),
    description             TEXT,
    valid_for_days          INTEGER CHECK (valid_for_days IS NULL OR valid_for_days BETWEEN 1 AND 36500),
    required_for_role_ids   TEXT NOT NULL DEFAULT '[]',   -- JSON array of job role ids
    active                  INTEGER NOT NULL DEFAULT 1,
    created_at              TEXT NOT NULL,
    updated_at              TEXT NOT NULL
);
CREATE INDEX training_items_org ON training_items (organization_id);

CREATE TABLE training_records (
    id                  BLOB PRIMARY KEY,
    organization_id     BLOB NOT NULL REFERENCES organizations(id),
    worker_id           BLOB NOT NULL REFERENCES workers(id),
    item_id             BLOB NOT NULL REFERENCES training_items(id),
    completed_on        TEXT NOT NULL,
    expires_on          TEXT,
    document_id         BLOB REFERENCES documents(id),
    certificate_number  TEXT,
    verified_by         BLOB REFERENCES users(id),
    created_at          TEXT NOT NULL
);
CREATE INDEX training_records_worker ON training_records (organization_id, worker_id, item_id);
CREATE INDEX training_records_expiry ON training_records (organization_id, expires_on);

CREATE TABLE training_assignments (
    id              BLOB PRIMARY KEY,
    organization_id BLOB NOT NULL REFERENCES organizations(id),
    worker_id       BLOB NOT NULL REFERENCES workers(id),
    item_id         BLOB NOT NULL REFERENCES training_items(id),
    due_on          TEXT NOT NULL,
    status          TEXT NOT NULL CHECK (status IN ('open', 'done', 'cancelled')),
    assigned_by     BLOB NOT NULL REFERENCES users(id),
    created_at      TEXT NOT NULL
);
CREATE INDEX training_assignments_worker ON training_assignments (organization_id, worker_id, status);

-- One row per (record, threshold) so each expiry reminder is sent once (TRN-3).
CREATE TABLE training_reminders (
    record_id       BLOB NOT NULL REFERENCES training_records(id),
    organization_id BLOB NOT NULL REFERENCES organizations(id),
    days_before     INTEGER NOT NULL,
    sent_at         TEXT NOT NULL,
    PRIMARY KEY (record_id, days_before)
);
