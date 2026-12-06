-- WP-300 scaffold / WP-309: webhook events, subscriptions and deliveries.
CREATE TABLE webhook_events (
    id              BLOB PRIMARY KEY,
    organization_id BLOB NOT NULL REFERENCES organizations(id),
    event           TEXT NOT NULL,
    payload         TEXT NOT NULL,
    fanned_out_at   TEXT,
    created_at      TEXT NOT NULL
);
CREATE INDEX webhook_events_pending ON webhook_events (fanned_out_at, created_at);

CREATE TABLE webhook_subscriptions (
    id              BLOB PRIMARY KEY,
    organization_id BLOB NOT NULL REFERENCES organizations(id),
    url             TEXT NOT NULL,
    events          TEXT NOT NULL,          -- JSON array of event names or ["*"]
    secret_enc      BLOB NOT NULL,          -- encrypted HMAC secret
    active          INTEGER NOT NULL DEFAULT 1,
    created_by      BLOB NOT NULL,
    created_at      TEXT NOT NULL,
    updated_at      TEXT NOT NULL
);

CREATE TABLE webhook_deliveries (
    id              BLOB PRIMARY KEY,
    organization_id BLOB NOT NULL REFERENCES organizations(id),
    subscription_id BLOB NOT NULL REFERENCES webhook_subscriptions(id),
    event_id        BLOB NOT NULL REFERENCES webhook_events(id),
    status          TEXT NOT NULL CHECK (status IN ('queued', 'delivered', 'failed')),
    attempts        INTEGER NOT NULL DEFAULT 0,
    next_attempt_at TEXT NOT NULL,
    last_status     INTEGER,
    last_error      TEXT,
    delivered_at    TEXT,
    created_at      TEXT NOT NULL
);
CREATE INDEX webhook_deliveries_due ON webhook_deliveries (status, next_attempt_at);
