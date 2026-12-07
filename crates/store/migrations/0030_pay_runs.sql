-- WP-404: pay runs (PRL-2, PRL-3, PRL-8). One run per pay period and legal employer.
-- Pay period, worker, agreement and input ids are foreign keys only into v0.1/v0.2 tables or pay_periods (WP-301,
-- an earlier milestone). Time and pay-input tables are referenced by plain id (rule 2 in v0.3-v0.5-design.md).

CREATE TABLE pay_runs (
    id                BLOB PRIMARY KEY,
    organization_id   BLOB NOT NULL REFERENCES organizations(id),
    pay_period_id     BLOB NOT NULL REFERENCES pay_periods(id),
    legal_employer_id BLOB NOT NULL REFERENCES legal_employers(id),
    status            TEXT NOT NULL CHECK (status IN ('draft', 'review', 'locked', 'exported')),
    gross_cents       INTEGER NOT NULL DEFAULT 0,
    worker_count      INTEGER NOT NULL DEFAULT 0,
    created_by        BLOB NOT NULL,
    locked_by         BLOB,
    locked_at         TEXT,
    notes             TEXT,
    created_at        TEXT NOT NULL,
    updated_at        TEXT NOT NULL,
    UNIQUE (organization_id, pay_period_id, legal_employer_id)
);
CREATE INDEX pay_runs_org_status ON pay_runs (organization_id, status);

CREATE TABLE pay_run_workers (
    id                BLOB PRIMARY KEY,
    organization_id   BLOB NOT NULL REFERENCES organizations(id),
    pay_run_id        BLOB NOT NULL REFERENCES pay_runs(id),
    worker_id         BLOB NOT NULL REFERENCES workers(id),
    worker_type       TEXT NOT NULL CHECK (worker_type IN ('employee', 'contractor')),
    gross_cents       INTEGER NOT NULL,
    worked_minutes    INTEGER NOT NULL DEFAULT 0,
    agreement_id      BLOB,
    -- JSON array of strings.
    warnings          TEXT NOT NULL DEFAULT '[]',
    -- JSON array of workweek summaries (overtime results).
    weeks             TEXT NOT NULL DEFAULT '[]',
    created_at        TEXT NOT NULL,
    UNIQUE (pay_run_id, worker_id)
);
CREATE INDEX pay_run_workers_worker ON pay_run_workers (organization_id, worker_id);

CREATE TABLE pay_run_lines (
    id                BLOB PRIMARY KEY,
    organization_id   BLOB NOT NULL REFERENCES organizations(id),
    pay_run_id        BLOB NOT NULL REFERENCES pay_runs(id),
    worker_id         BLOB NOT NULL REFERENCES workers(id),
    position          INTEGER NOT NULL,
    earning           TEXT NOT NULL,
    role_id           BLOB,
    minutes           INTEGER,
    quantity          INTEGER,
    rate_cents        INTEGER,
    amount_cents      INTEGER NOT NULL,
    explanation       TEXT NOT NULL,
    -- JSON array of the ids this line was calculated from (entries, work logs, pay inputs, agreement).
    source_ids        TEXT NOT NULL DEFAULT '[]',
    -- Retro lines only: the earlier pay period this line pays for.
    for_period_id     BLOB,
    created_at        TEXT NOT NULL
);
CREATE INDEX pay_run_lines_run_worker ON pay_run_lines (organization_id, pay_run_id, worker_id);
CREATE INDEX pay_run_lines_retro ON pay_run_lines (organization_id, worker_id, earning, for_period_id);
