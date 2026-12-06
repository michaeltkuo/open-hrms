-- WP-402: time-off requests and their approval state (PTO-3).
-- Usage is posted to time_off_ledger on approval; this table holds the request and its decision.
-- No foreign keys into other v0.3-v0.5 tables; worker and type ids are checked in code.

CREATE TABLE time_off_requests (
    id              BLOB PRIMARY KEY,
    organization_id BLOB NOT NULL REFERENCES organizations(id),
    worker_id       BLOB NOT NULL REFERENCES workers(id),
    type_id         BLOB NOT NULL REFERENCES time_off_types(id),
    days            TEXT NOT NULL,            -- JSON array of {"date": "YYYY-MM-DD", "minutes": n}, sorted, unique dates
    start_date      TEXT NOT NULL,            -- first day requested
    end_date        TEXT NOT NULL,            -- last day requested
    total_minutes   INTEGER NOT NULL,
    note            TEXT,
    status          TEXT NOT NULL CHECK (status IN ('pending', 'approved', 'denied', 'cancelled')),
    decided_by      BLOB,
    decided_at      TEXT,
    decision_note   TEXT,
    created_at      TEXT NOT NULL,
    updated_at      TEXT NOT NULL
);
CREATE INDEX time_off_requests_worker ON time_off_requests (organization_id, worker_id, status);
CREATE INDEX time_off_requests_dates ON time_off_requests (organization_id, status, start_date, end_date);
