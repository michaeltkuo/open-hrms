-- WP-505: offboarding cases and their task checklists.
-- No foreign keys into other v0.3-v0.5 tables; those ids are checked in code.

CREATE TABLE offboardings (
    id                  BLOB PRIMARY KEY,
    organization_id     BLOB NOT NULL REFERENCES organizations(id),
    worker_id           BLOB NOT NULL REFERENCES workers(id),
    personnel_action_id BLOB REFERENCES personnel_actions(id),
    separation          TEXT NOT NULL CHECK (separation IN ('voluntary', 'involuntary', 'end_of_contract', 'retirement', 'death', 'other')),
    reason              TEXT NOT NULL,
    notice_date         TEXT,
    last_day            TEXT NOT NULL,
    rehire_eligible     INTEGER,
    status              TEXT NOT NULL CHECK (status IN ('open', 'complete', 'cancelled')),
    created_by          BLOB NOT NULL REFERENCES users(id),
    created_at          TEXT NOT NULL,
    completed_at        TEXT
);
CREATE INDEX offboardings_org_status ON offboardings (organization_id, status);
-- At most one open offboarding per worker.
CREATE UNIQUE INDEX offboardings_one_open_per_worker ON offboardings (worker_id) WHERE status = 'open';

CREATE TABLE offboarding_tasks (
    id              BLOB PRIMARY KEY,
    organization_id BLOB NOT NULL REFERENCES organizations(id),
    offboarding_id  BLOB NOT NULL REFERENCES offboardings(id),
    key             TEXT NOT NULL,
    title           TEXT NOT NULL,
    assignee        TEXT NOT NULL CHECK (assignee IN ('employer', 'worker', 'manager')),
    due_on          TEXT,
    status          TEXT NOT NULL CHECK (status IN ('open', 'done', 'waived')),
    note            TEXT,
    completed_by    BLOB REFERENCES users(id),
    completed_at    TEXT,
    position        INTEGER NOT NULL,
    UNIQUE (offboarding_id, key)
);
CREATE INDEX offboarding_tasks_offboarding ON offboarding_tasks (organization_id, offboarding_id, position);
