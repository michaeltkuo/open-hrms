-- WP-209: document templates with merge fields.
CREATE TABLE templates (
    id              BLOB PRIMARY KEY,
    organization_id BLOB NOT NULL REFERENCES organizations(id),
    kind            TEXT NOT NULL CHECK (kind IN ('offer_letter', 'contractor_agreement')),
    name            TEXT NOT NULL,
    body            TEXT NOT NULL,
    active          INTEGER NOT NULL DEFAULT 1,
    created_at      TEXT NOT NULL,
    updated_at      TEXT NOT NULL
);
CREATE INDEX templates_kind ON templates (organization_id, kind, active);
