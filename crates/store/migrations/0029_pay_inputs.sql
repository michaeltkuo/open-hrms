-- WP-405: pay inputs (commission sales, unit counts, bonuses, reimbursements, adjustments).
-- Pay runs (WP-404) read approved inputs for a period and mark them included.
-- No foreign keys into other v0.3-v0.5 tables; pay_run_id is checked by WP-404 when it is set.

CREATE TABLE pay_inputs (
    id              BLOB PRIMARY KEY,
    organization_id BLOB NOT NULL REFERENCES organizations(id),
    worker_id       BLOB NOT NULL REFERENCES workers(id),
    date            TEXT NOT NULL,            -- YYYY-MM-DD; booking, payment or work date (see InputKind)
    kind            TEXT NOT NULL,            -- JSON object with the variant name in "type"
    amount_cents    INTEGER,                  -- NULL for commission_sale and units
    note            TEXT,
    status          TEXT NOT NULL CHECK (status IN ('submitted', 'approved', 'rejected', 'included')),
    pay_run_id      BLOB,                     -- set when a pay run includes the input
    created_by      BLOB NOT NULL,
    decided_by      BLOB,
    decided_at      TEXT,
    created_at      TEXT NOT NULL,
    updated_at      TEXT NOT NULL
);
CREATE INDEX pay_inputs_worker ON pay_inputs (organization_id, worker_id, date, status);
CREATE INDEX pay_inputs_status ON pay_inputs (organization_id, status, date);
