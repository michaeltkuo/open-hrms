-- WP-306: timesheets per pay period (TIME-4, TIME-5).

CREATE TABLE timesheets (
    id              BLOB PRIMARY KEY,
    organization_id BLOB NOT NULL REFERENCES organizations(id),
    worker_id       BLOB NOT NULL REFERENCES workers(id),
    -- Plain id: pay periods are owned by WP-301, so no foreign key across work packages.
    pay_period_id   BLOB NOT NULL,
    status          TEXT NOT NULL DEFAULT 'draft'
                    CHECK (status IN ('draft', 'submitted', 'approved', 'locked')),
    submitted_at    TEXT,
    approved_by     BLOB,
    approved_at     TEXT,
    locked_at       TEXT,
    -- JSON array of { author, text, at }.
    comments        TEXT NOT NULL DEFAULT '[]',
    created_at      TEXT NOT NULL,
    updated_at      TEXT NOT NULL,
    UNIQUE (worker_id, pay_period_id)
);
CREATE INDEX timesheets_org ON timesheets (organization_id);
CREATE INDEX timesheets_period ON timesheets (organization_id, pay_period_id, status);
