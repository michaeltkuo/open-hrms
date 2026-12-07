-- WP-203: invites, password resets, session expiry, login rate limiting.
ALTER TABLE api_tokens ADD COLUMN expires_at TEXT;

CREATE TABLE link_tokens (
    id              BLOB PRIMARY KEY,
    organization_id BLOB NOT NULL REFERENCES organizations(id),
    user_id         BLOB NOT NULL REFERENCES users(id),
    purpose         TEXT NOT NULL CHECK (purpose IN ('invite', 'password_reset')),
    token_hash      TEXT NOT NULL UNIQUE,
    expires_at      TEXT NOT NULL,
    used_at         TEXT,
    created_at      TEXT NOT NULL
);
CREATE INDEX link_tokens_user ON link_tokens (user_id, purpose);

CREATE TABLE login_failures (
    id     INTEGER PRIMARY KEY AUTOINCREMENT,
    email  TEXT NOT NULL,
    ip     TEXT NOT NULL,
    at     TEXT NOT NULL
);
CREATE INDEX login_failures_email ON login_failures (email, at);
CREATE INDEX login_failures_ip ON login_failures (ip, at);
