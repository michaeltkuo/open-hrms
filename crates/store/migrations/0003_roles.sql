-- WP-101: job roles (kinds of work). Not access roles.

CREATE TABLE job_roles (
    id                   BLOB PRIMARY KEY,
    organization_id      BLOB NOT NULL REFERENCES organizations(id),
    name                 TEXT NOT NULL,
    description          TEXT,
    default_pay_basis    TEXT NOT NULL CHECK (default_pay_basis IN
                           ('hourly', 'per_event', 'per_shift', 'daily', 'salary', 'project_fee')),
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
CREATE INDEX job_roles_org ON job_roles (organization_id);
