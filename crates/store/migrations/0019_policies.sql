-- WP-212: policies (versioned) and acknowledgements (POL).
CREATE TABLE policies (
    id                     BLOB PRIMARY KEY,
    organization_id        BLOB NOT NULL REFERENCES organizations(id),
    title                  TEXT NOT NULL,
    body                   TEXT NOT NULL,
    version                INTEGER NOT NULL DEFAULT 0,
    status                 TEXT NOT NULL CHECK (status IN ('draft', 'published', 'archived')),
    worker_types           TEXT NOT NULL DEFAULT '["employee","contractor"]',
    required_at_onboarding INTEGER NOT NULL DEFAULT 0,
    requires_signature     INTEGER NOT NULL DEFAULT 0,
    published_at           TEXT,
    created_by             BLOB NOT NULL,
    created_at             TEXT NOT NULL,
    updated_at             TEXT NOT NULL
);

CREATE TABLE policy_versions (
    policy_id       BLOB NOT NULL REFERENCES policies(id),
    version         INTEGER NOT NULL,
    title           TEXT NOT NULL,
    body            TEXT NOT NULL,
    published_at    TEXT NOT NULL,
    PRIMARY KEY (policy_id, version)
);

CREATE TABLE policy_acknowledgements (
    id              BLOB PRIMARY KEY,
    organization_id BLOB NOT NULL REFERENCES organizations(id),
    policy_id       BLOB NOT NULL REFERENCES policies(id),
    policy_version  INTEGER NOT NULL,
    worker_id       BLOB NOT NULL REFERENCES workers(id),
    user_id         BLOB NOT NULL,
    signature_id    BLOB REFERENCES signatures(id),
    acknowledged_at TEXT NOT NULL,
    UNIQUE (policy_id, policy_version, worker_id)
);
