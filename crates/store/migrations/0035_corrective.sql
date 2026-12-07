-- WP-502: corrective actions and performance improvement plans (FBK-6).
-- Acknowledgement is recorded as a signature (WP-204); the signature id is stored here.
-- No foreign keys into other v0.3-v0.5 tables.

CREATE TABLE corrective_actions (
    id               BLOB PRIMARY KEY,
    organization_id  BLOB NOT NULL REFERENCES organizations(id),
    worker_id        BLOB NOT NULL REFERENCES workers(id),
    level            TEXT NOT NULL CHECK (level IN ('verbal_warning', 'written_warning', 'final_warning', 'pip')),
    incident_date    TEXT NOT NULL,
    summary          TEXT NOT NULL,
    details          TEXT NOT NULL DEFAULT '',
    expectations     TEXT NOT NULL DEFAULT '',
    consequences     TEXT NOT NULL DEFAULT '',
    pip_start        TEXT,
    pip_end          TEXT,
    status           TEXT NOT NULL CHECK (status IN ('draft', 'issued', 'acknowledged', 'closed')),
    issued_at        TEXT,
    issued_by        BLOB REFERENCES users(id),
    acknowledged_at  TEXT,
    signature_id     BLOB REFERENCES signatures(id),
    worker_comment   TEXT,
    outcome          TEXT CHECK (outcome IS NULL OR outcome IN ('successful', 'extended', 'unsuccessful')),
    closed_at        TEXT,
    created_by       BLOB NOT NULL REFERENCES users(id),
    created_at       TEXT NOT NULL,
    updated_at       TEXT NOT NULL,
    CHECK (level = 'pip' OR (pip_start IS NULL AND pip_end IS NULL))
);
CREATE INDEX corrective_actions_worker ON corrective_actions (organization_id, worker_id, created_at);
