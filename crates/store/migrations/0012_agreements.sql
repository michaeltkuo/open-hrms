-- WP-205: compensation agreements (versioned) and their pay lines.
CREATE TABLE compensation_agreements (
    id              BLOB PRIMARY KEY,
    organization_id BLOB NOT NULL REFERENCES organizations(id),
    worker_id       BLOB NOT NULL REFERENCES workers(id),
    version         INTEGER NOT NULL,
    effective_date  TEXT NOT NULL,
    notes           TEXT,
    source_offer_id BLOB,
    created_by      BLOB NOT NULL,
    created_at      TEXT NOT NULL,
    updated_at      TEXT NOT NULL,
    UNIQUE (worker_id, version)
);
CREATE INDEX compensation_agreements_worker ON compensation_agreements (organization_id, worker_id, effective_date);

CREATE TABLE pay_lines (
    id               BLOB PRIMARY KEY,
    organization_id  BLOB NOT NULL REFERENCES organizations(id),
    agreement_id     BLOB NOT NULL REFERENCES compensation_agreements(id),
    position         INTEGER NOT NULL,
    role_id          BLOB REFERENCES job_roles(id),
    basis            TEXT NOT NULL CHECK (basis IN ('hourly', 'per_event', 'per_shift', 'daily', 'salary',
                                                    'project_fee', 'per_unit', 'commission')),
    amount_cents     INTEGER NOT NULL,
    unit_label       TEXT,
    commission_bps   INTEGER,
    commission_base  TEXT CHECK (commission_base IN ('booked', 'collected')),
    draw_cents       INTEGER,
    overtime_eligible INTEGER NOT NULL DEFAULT 0,
    description      TEXT
);
CREATE INDEX pay_lines_agreement ON pay_lines (agreement_id, position);
