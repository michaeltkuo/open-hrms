-- WP-406: export profiles (PRL-4). Built-in profiles live in code (`hrms_core::exports::builtin_profiles`) and are not
-- stored; only organization-defined profiles have rows here.

CREATE TABLE export_profiles (
    id                  BLOB PRIMARY KEY,
    organization_id     BLOB NOT NULL REFERENCES organizations(id),
    name                TEXT NOT NULL,
    -- JSON array of { "column": "<snake_case Column>", "header": "<text>" }.
    columns             TEXT NOT NULL,
    granularity         TEXT NOT NULL CHECK (granularity IN ('line_per_earning', 'row_per_worker')),
    -- JSON object: earning type (snake_case) -> code text.
    earning_codes       TEXT NOT NULL DEFAULT '{}',
    include_contractors INTEGER NOT NULL DEFAULT 0 CHECK (include_contractors IN (0, 1)),
    date_format         TEXT NOT NULL,
    created_at          TEXT NOT NULL,
    updated_at          TEXT NOT NULL,
    UNIQUE (organization_id, name)
);
