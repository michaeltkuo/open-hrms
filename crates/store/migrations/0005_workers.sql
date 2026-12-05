-- WP-103: workers (W-2 employees and 1099 contractors) and their encrypted sensitive data.

CREATE TABLE workers (
    id                  BLOB PRIMARY KEY,
    organization_id     BLOB NOT NULL REFERENCES organizations(id),
    legal_first_name    TEXT NOT NULL,
    legal_middle_name   TEXT,
    legal_last_name     TEXT NOT NULL,
    preferred_name      TEXT,
    email               TEXT,
    phone               TEXT,
    address_line1       TEXT,
    address_line2       TEXT,
    address_city        TEXT,
    address_state       TEXT,
    address_postal_code TEXT,
    custom_fields       TEXT NOT NULL DEFAULT '{}',
    worker_type         TEXT NOT NULL CHECK (worker_type IN ('employee', 'contractor')),
    status              TEXT NOT NULL CHECK (status IN ('candidate', 'onboarding', 'active', 'inactive', 'terminated')),
    legal_employer_id   BLOB NOT NULL REFERENCES legal_employers(id),
    home_location_id    BLOB REFERENCES work_locations(id),
    department_id       BLOB,
    manager_id          BLOB REFERENCES workers(id),
    flsa_status         TEXT CHECK (flsa_status IN ('non_exempt', 'exempt')),
    contractor_entity   TEXT CHECK (contractor_entity IN ('individual', 'business')),
    business_name       TEXT,
    start_date          TEXT,
    end_date            TEXT,
    tin_last4           TEXT,
    created_at          TEXT NOT NULL,
    updated_at          TEXT NOT NULL
);
CREATE INDEX workers_org ON workers (organization_id);
CREATE UNIQUE INDEX workers_email ON workers (organization_id, email COLLATE NOCASE) WHERE email IS NOT NULL;

CREATE TABLE worker_sensitive (
    worker_id        BLOB PRIMARY KEY REFERENCES workers(id),
    organization_id  BLOB NOT NULL REFERENCES organizations(id),
    tin_enc          BLOB,
    tin_type         TEXT CHECK (tin_type IN ('ssn', 'ein')),
    dob_enc          BLOB,
    bank_routing_enc BLOB,
    bank_account_enc BLOB,
    updated_at       TEXT NOT NULL
);
