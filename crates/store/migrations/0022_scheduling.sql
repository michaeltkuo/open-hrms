-- WP-302: events, shifts and shift assignments.
-- No foreign keys into other v0.3-v0.5 tables; those ids are checked in code.

CREATE TABLE events (
    id              BLOB PRIMARY KEY,
    organization_id BLOB NOT NULL REFERENCES organizations(id),
    name            TEXT NOT NULL,
    location_id     BLOB REFERENCES work_locations(id),
    starts_on       TEXT NOT NULL,
    ends_on         TEXT NOT NULL,
    notes           TEXT,
    custom_fields   TEXT NOT NULL DEFAULT '{}',
    status          TEXT NOT NULL CHECK (status IN ('draft', 'confirmed', 'cancelled')),
    created_at      TEXT NOT NULL,
    updated_at      TEXT NOT NULL
);
CREATE INDEX events_org ON events (organization_id, starts_on);

CREATE TABLE shifts (
    id                   BLOB PRIMARY KEY,
    organization_id      BLOB NOT NULL REFERENCES organizations(id),
    event_id             BLOB REFERENCES events(id),
    location_id          BLOB NOT NULL REFERENCES work_locations(id),
    role_id              BLOB NOT NULL REFERENCES job_roles(id),
    starts_at            TEXT NOT NULL,
    ends_at              TEXT NOT NULL,
    unpaid_break_minutes INTEGER NOT NULL DEFAULT 0,
    headcount            INTEGER NOT NULL,
    fill_method          TEXT NOT NULL CHECK (fill_method IN ('assign', 'claim', 'request')),
    pay_override         TEXT,
    notes                TEXT,
    status               TEXT NOT NULL CHECK (status IN ('draft', 'published', 'cancelled')),
    published_at         TEXT,
    created_at           TEXT NOT NULL,
    updated_at           TEXT NOT NULL
);
CREATE INDEX shifts_org_start ON shifts (organization_id, starts_at);
CREATE INDEX shifts_event ON shifts (organization_id, event_id);

CREATE TABLE shift_assignments (
    id              BLOB PRIMARY KEY,
    organization_id BLOB NOT NULL REFERENCES organizations(id),
    shift_id        BLOB NOT NULL REFERENCES shifts(id),
    worker_id       BLOB NOT NULL REFERENCES workers(id),
    status          TEXT NOT NULL CHECK (status IN ('assigned', 'offered', 'declined', 'dropped', 'removed')),
    assigned_by     BLOB NOT NULL REFERENCES users(id),
    created_at      TEXT NOT NULL,
    updated_at      TEXT NOT NULL,
    UNIQUE (shift_id, worker_id)
);
CREATE INDEX shift_assignments_worker ON shift_assignments (organization_id, worker_id, status);
