-- WP-105: custom field definitions (PRD ORG-5). Values are not stored here.

CREATE TABLE custom_field_defs (
    id              BLOB PRIMARY KEY,
    organization_id BLOB NOT NULL REFERENCES organizations(id),
    entity          TEXT NOT NULL CHECK (entity IN ('worker', 'event', 'shift', 'agreement')),
    field_key       TEXT NOT NULL,
    label           TEXT NOT NULL,
    field_type      TEXT NOT NULL CHECK (field_type IN ('text', 'number', 'date', 'select', 'link', 'boolean')),
    options         TEXT NOT NULL DEFAULT '[]',   -- JSON array of strings (select only)
    required        INTEGER NOT NULL DEFAULT 0,
    help_text       TEXT,
    position        INTEGER NOT NULL,
    active          INTEGER NOT NULL DEFAULT 1,
    created_at      TEXT NOT NULL,
    updated_at      TEXT NOT NULL,
    UNIQUE (organization_id, entity, field_key)
);
CREATE INDEX custom_field_defs_org ON custom_field_defs (organization_id, entity);
