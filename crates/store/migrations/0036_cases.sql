-- WP-503: HR cases (CASE-1..3).
-- Confidential case files: parties, assignees, and an append-only entry log.
-- Evidence is a confidential `other` document (WP-206); the document id is stored here.
-- No foreign keys into other v0.3-v0.5 tables; document ids are checked in code.

CREATE TABLE cases (
    id              BLOB PRIMARY KEY,
    organization_id BLOB NOT NULL REFERENCES organizations(id),
    number          TEXT NOT NULL,            -- "CASE-2026-0001", unique per organization
    case_type       TEXT NOT NULL CHECK (case_type IN ('complaint', 'harassment_discrimination', 'investigation', 'accommodation', 'workplace_injury', 'other')),
    status          TEXT NOT NULL CHECK (status IN ('open', 'investigating', 'resolved', 'closed')),
    title           TEXT NOT NULL,
    summary         TEXT NOT NULL,
    intake_by       BLOB NOT NULL REFERENCES users(id),
    intake_channel  TEXT NOT NULL CHECK (intake_channel IN ('hr', 'manager', 'self', 'other')),
    opened_on       TEXT NOT NULL,
    outcome         TEXT,
    closed_on       TEXT,
    created_at      TEXT NOT NULL,
    updated_at      TEXT NOT NULL,
    UNIQUE (organization_id, number)
);
CREATE INDEX cases_org_status ON cases (organization_id, status);

CREATE TABLE case_assignees (
    case_id         BLOB NOT NULL REFERENCES cases(id),
    organization_id BLOB NOT NULL REFERENCES organizations(id),
    user_id         BLOB NOT NULL REFERENCES users(id),
    PRIMARY KEY (case_id, user_id)
);
CREATE INDEX case_assignees_user ON case_assignees (organization_id, user_id);

CREATE TABLE case_parties (
    id              BLOB PRIMARY KEY,
    organization_id BLOB NOT NULL REFERENCES organizations(id),
    case_id         BLOB NOT NULL REFERENCES cases(id),
    worker_id       BLOB REFERENCES workers(id),   -- set for a worker; otherwise `name` is set
    name            TEXT,                          -- a non-worker party
    role            TEXT NOT NULL CHECK (role IN ('reporter', 'subject', 'witness', 'affected')),
    created_at      TEXT NOT NULL
);
CREATE INDEX case_parties_case ON case_parties (organization_id, case_id);
CREATE INDEX case_parties_worker ON case_parties (organization_id, worker_id);

CREATE TABLE case_entries (
    id              BLOB PRIMARY KEY,
    organization_id BLOB NOT NULL REFERENCES organizations(id),
    case_id         BLOB NOT NULL REFERENCES cases(id),
    author_user_id  BLOB NOT NULL REFERENCES users(id),
    kind            TEXT NOT NULL CHECK (kind IN ('note', 'interview', 'evidence', 'status_change', 'outcome')),
    body            TEXT NOT NULL,
    document_id     BLOB REFERENCES documents(id),
    at              TEXT NOT NULL
);
CREATE INDEX case_entries_case ON case_entries (organization_id, case_id, at);

-- Entries are append-only: the database refuses changes, not only the API.
CREATE TRIGGER case_entries_no_update BEFORE UPDATE ON case_entries
BEGIN
    SELECT RAISE(ABORT, 'case entries are append-only');
END;

CREATE TRIGGER case_entries_no_delete BEFORE DELETE ON case_entries
BEGIN
    SELECT RAISE(ABORT, 'case entries are append-only');
END;
