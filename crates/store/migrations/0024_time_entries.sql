-- WP-305: time clock and time entries (TIME-1, TIME-2, TIME-3, TIME-6).

CREATE TABLE time_entries (
    id              BLOB PRIMARY KEY,
    organization_id BLOB NOT NULL REFERENCES organizations(id),
    worker_id       BLOB NOT NULL REFERENCES workers(id),
    role_id         BLOB NOT NULL REFERENCES job_roles(id),
    location_id     BLOB REFERENCES work_locations(id),
    -- Plain id: shifts are owned by WP-302, so no foreign key across work packages.
    shift_id        BLOB,
    clock_in        TEXT NOT NULL,
    clock_out       TEXT,
    -- JSON array of { start, end, paid }.
    breaks          TEXT NOT NULL DEFAULT '[]',
    source          TEXT NOT NULL CHECK (source IN ('clock', 'manual', 'import')),
    notes           TEXT,
    work_date       TEXT NOT NULL,
    locked          INTEGER NOT NULL DEFAULT 0,
    voided          INTEGER NOT NULL DEFAULT 0,
    created_by      BLOB NOT NULL,
    created_at      TEXT NOT NULL,
    updated_at      TEXT NOT NULL
);
CREATE INDEX time_entries_worker ON time_entries (organization_id, worker_id, clock_in);
CREATE INDEX time_entries_work_date ON time_entries (organization_id, work_date);
-- At most one open clock entry per worker. Backstop for the 409 check in the store.
CREATE UNIQUE INDEX time_entries_one_open ON time_entries (worker_id)
    WHERE clock_out IS NULL AND voided = 0;

CREATE TABLE time_entry_revisions (
    id              BLOB PRIMARY KEY,
    organization_id BLOB NOT NULL REFERENCES organizations(id),
    entry_id        BLOB NOT NULL REFERENCES time_entries(id),
    changed_by      BLOB NOT NULL,
    reason          TEXT NOT NULL,
    before_json     TEXT NOT NULL,
    after_json      TEXT NOT NULL,
    at              TEXT NOT NULL
);
CREATE INDEX time_entry_revisions_entry ON time_entry_revisions (entry_id, at);
