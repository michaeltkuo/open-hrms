-- WP-000 reference slice: legal employers and work locations.

CREATE TABLE legal_employers (
    id              BLOB PRIMARY KEY,
    organization_id BLOB NOT NULL REFERENCES organizations(id),
    name            TEXT NOT NULL,
    ein             TEXT,
    address_line1   TEXT NOT NULL,
    address_line2   TEXT,
    address_city    TEXT NOT NULL,
    address_state   TEXT NOT NULL,
    address_postal_code TEXT NOT NULL,
    active          INTEGER NOT NULL DEFAULT 1,
    created_at      TEXT NOT NULL,
    updated_at      TEXT NOT NULL
);
CREATE INDEX legal_employers_org ON legal_employers (organization_id);

CREATE TABLE work_locations (
    id                BLOB PRIMARY KEY,
    organization_id   BLOB NOT NULL REFERENCES organizations(id),
    legal_employer_id BLOB NOT NULL REFERENCES legal_employers(id),
    name              TEXT NOT NULL,
    address_line1     TEXT NOT NULL,
    address_line2     TEXT,
    address_city      TEXT NOT NULL,
    address_state     TEXT NOT NULL,
    address_postal_code TEXT NOT NULL,
    time_zone         TEXT NOT NULL,
    active            INTEGER NOT NULL DEFAULT 1,
    created_at        TEXT NOT NULL,
    updated_at        TEXT NOT NULL
);
CREATE INDEX work_locations_org ON work_locations (organization_id);
