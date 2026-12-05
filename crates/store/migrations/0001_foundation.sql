-- WP-000. Conventions for every table:
--   id BLOB PRIMARY KEY (UUID v7), organization_id BLOB NOT NULL,
--   created_at / updated_at TEXT (RFC 3339, UTC), money as INTEGER cents.

CREATE TABLE organizations (
    id          BLOB PRIMARY KEY,
    name        TEXT NOT NULL,
    created_at  TEXT NOT NULL
);

CREATE TABLE users (
    id              BLOB PRIMARY KEY,
    organization_id BLOB NOT NULL REFERENCES organizations(id),
    email           TEXT NOT NULL,
    display_name    TEXT NOT NULL,
    password_hash   TEXT,
    worker_id       BLOB,
    active          INTEGER NOT NULL DEFAULT 1,
    created_at      TEXT NOT NULL,
    UNIQUE (organization_id, email)
);

CREATE TABLE user_roles (
    user_id BLOB NOT NULL REFERENCES users(id),
    role    TEXT NOT NULL,
    PRIMARY KEY (user_id, role)
);

CREATE TABLE api_tokens (
    id            BLOB PRIMARY KEY,
    user_id       BLOB NOT NULL REFERENCES users(id),
    name          TEXT NOT NULL,
    token_hash    TEXT NOT NULL UNIQUE,
    actor_type    TEXT NOT NULL CHECK (actor_type IN ('user', 'agent')),
    created_at    TEXT NOT NULL,
    last_used_at  TEXT,
    revoked_at    TEXT
);

CREATE TABLE audit_log (
    id              BLOB PRIMARY KEY,
    organization_id BLOB NOT NULL,
    actor_user_id   BLOB NOT NULL,
    actor_type      TEXT NOT NULL,
    action          TEXT NOT NULL,      -- e.g. 'create', 'update', 'delete', 'view_sensitive'
    entity_type     TEXT NOT NULL,      -- e.g. 'legal_employer'
    entity_id       BLOB NOT NULL,
    before_json     TEXT,
    after_json      TEXT,
    at              TEXT NOT NULL
);
CREATE INDEX audit_log_entity ON audit_log (organization_id, entity_type, entity_id);
CREATE INDEX audit_log_at ON audit_log (organization_id, at);
