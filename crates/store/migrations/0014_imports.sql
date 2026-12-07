-- WP-207: saved column profiles for CSV import.
CREATE TABLE import_profiles (
    id              BLOB PRIMARY KEY,
    organization_id BLOB NOT NULL REFERENCES organizations(id),
    name            TEXT NOT NULL,
    entity          TEXT NOT NULL CHECK (entity IN ('worker')),
    mapping         TEXT NOT NULL,   -- JSON object: our field name -> CSV header
    date_format     TEXT NOT NULL DEFAULT '%Y-%m-%d',
    created_at      TEXT NOT NULL,
    updated_at      TEXT NOT NULL,
    UNIQUE (organization_id, name)
);
