-- WP-102: hierarchical departments.
-- Sibling-name uniqueness is enforced in the service (SQLite treats NULL parents as distinct).

CREATE TABLE departments (
    id              BLOB PRIMARY KEY,
    organization_id BLOB NOT NULL REFERENCES organizations(id),
    name            TEXT NOT NULL,
    code            TEXT,
    parent_id       BLOB REFERENCES departments(id),
    active          INTEGER NOT NULL DEFAULT 1,
    created_at      TEXT NOT NULL,
    updated_at      TEXT NOT NULL
);
CREATE INDEX departments_org ON departments (organization_id);
CREATE UNIQUE INDEX departments_code_unique ON departments (organization_id, code) WHERE code IS NOT NULL;
