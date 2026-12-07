-- WP-308: contractor work logs (TIME-11). Contractors are paid for completed gigs, units or optional hours.
-- Shift, event and payment ids are plain BLOBs: their tables belong to WP-302 and WP-407 (no foreign keys
-- into other v0.3-v0.5 tables; see v0.3-v0.5-design.md rule 2).

CREATE TABLE work_logs (
    id              BLOB PRIMARY KEY,
    organization_id BLOB NOT NULL REFERENCES organizations(id),
    worker_id       BLOB NOT NULL REFERENCES workers(id),
    work_date       TEXT NOT NULL,
    role_id         BLOB REFERENCES job_roles(id),
    shift_id        BLOB,
    event_id        BLOB,
    description     TEXT NOT NULL,
    quantity        INTEGER,
    minutes         INTEGER,
    amount_cents    INTEGER,
    status          TEXT NOT NULL CHECK (status IN ('submitted', 'approved', 'rejected', 'paid')),
    submitted_by    BLOB NOT NULL REFERENCES users(id),
    decided_by      BLOB REFERENCES users(id),
    decided_at      TEXT,
    decision_note   TEXT,
    payment_id      BLOB,
    created_at      TEXT NOT NULL,
    updated_at      TEXT NOT NULL
);
CREATE INDEX work_logs_org_worker ON work_logs (organization_id, worker_id, work_date);
CREATE INDEX work_logs_org_status ON work_logs (organization_id, status);
