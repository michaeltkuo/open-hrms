-- WP-515: job roles can be paid per unit and by commission.
-- SQLite cannot alter a CHECK constraint, so job_roles is rebuilt. Child tables
-- (agreements, shifts, time entries, work logs) reference job_roles by name, and with
-- foreign keys on the DROP would fail while they point at it. So: the rows are parked in
-- a backup table, job_roles is dropped and recreated with the widened CHECK, and the rows
-- are copied back. defer_foreign_keys holds the children's pending references until
-- commit; re-inserting each parent row resolves them, so the commit check passes.
-- Keeps the name job_roles throughout, so child references are untouched.
PRAGMA defer_foreign_keys = ON;

CREATE TABLE job_roles_backup AS SELECT * FROM job_roles;

DROP TABLE job_roles;

CREATE TABLE job_roles (
    id                   BLOB PRIMARY KEY,
    organization_id      BLOB NOT NULL REFERENCES organizations(id),
    name                 TEXT NOT NULL,
    description          TEXT,
    default_pay_basis    TEXT NOT NULL CHECK (default_pay_basis IN
                           ('hourly', 'per_event', 'per_shift', 'daily', 'salary', 'project_fee',
                            'per_unit', 'commission')),
    default_rate_cents   INTEGER CHECK (default_rate_cents IS NULL OR default_rate_cents >= 0),
    eligibility          TEXT NOT NULL CHECK (eligibility IN ('employees', 'contractors', 'both')),
    workers_comp_code    TEXT,
    eeo1_category        TEXT CHECK (eeo1_category IS NULL OR eeo1_category IN
                           ('executive_senior_officials', 'first_mid_officials', 'professionals',
                            'technicians', 'sales_workers', 'administrative_support',
                            'craft_workers', 'operatives', 'laborers_helpers', 'service_workers')),
    flsa_exempt_eligible INTEGER NOT NULL DEFAULT 0,
    active               INTEGER NOT NULL DEFAULT 1,
    created_at           TEXT NOT NULL,
    updated_at           TEXT NOT NULL,
    UNIQUE (organization_id, name COLLATE NOCASE)
);

INSERT INTO job_roles (id, organization_id, name, description, default_pay_basis, default_rate_cents,
                       eligibility, workers_comp_code, eeo1_category, flsa_exempt_eligible, active,
                       created_at, updated_at)
SELECT id, organization_id, name, description, default_pay_basis, default_rate_cents,
       eligibility, workers_comp_code, eeo1_category, flsa_exempt_eligible, active,
       created_at, updated_at
FROM job_roles_backup;

DROP TABLE job_roles_backup;

CREATE INDEX job_roles_org ON job_roles (organization_id);
