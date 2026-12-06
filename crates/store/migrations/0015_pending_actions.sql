-- WP-208: operations an agent proposed that wait for a person (PLT-8).
CREATE TABLE pending_actions (
    id              BLOB PRIMARY KEY,
    organization_id BLOB NOT NULL REFERENCES organizations(id),
    kind            TEXT NOT NULL,
    summary         TEXT NOT NULL,
    payload         TEXT NOT NULL,
    status          TEXT NOT NULL CHECK (status IN ('pending', 'approved', 'rejected', 'failed')),
    requested_by    BLOB NOT NULL,
    decided_by      BLOB,
    decided_at      TEXT,
    decision_note   TEXT,
    result          TEXT,
    created_at      TEXT NOT NULL,
    updated_at      TEXT NOT NULL
);
CREATE INDEX pending_actions_status ON pending_actions (organization_id, status, created_at);
