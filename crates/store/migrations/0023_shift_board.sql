-- WP-303: shift board. Requests, drops and swaps reference shifts and workers from WP-302 and v0.1.
-- Assignments stay in shift_assignments (WP-302). No foreign keys into other v0.3-v0.5 tables.

CREATE TABLE shift_requests (
    id              BLOB PRIMARY KEY,
    organization_id BLOB NOT NULL REFERENCES organizations(id),
    shift_id        BLOB NOT NULL REFERENCES shifts(id),
    worker_id       BLOB NOT NULL REFERENCES workers(id),
    status          TEXT NOT NULL CHECK (status IN ('pending', 'approved', 'declined', 'withdrawn')),
    decided_by      BLOB REFERENCES users(id),
    decided_at      TEXT,
    created_at      TEXT NOT NULL,
    updated_at      TEXT NOT NULL
);
CREATE INDEX shift_requests_org_status ON shift_requests (organization_id, status);
CREATE INDEX shift_requests_shift ON shift_requests (organization_id, shift_id, worker_id);
CREATE UNIQUE INDEX shift_requests_one_pending ON shift_requests (shift_id, worker_id) WHERE status = 'pending';

CREATE TABLE shift_drops (
    id                 BLOB PRIMARY KEY,
    organization_id    BLOB NOT NULL REFERENCES organizations(id),
    shift_id           BLOB NOT NULL REFERENCES shifts(id),
    worker_id          BLOB NOT NULL REFERENCES workers(id),
    status             TEXT NOT NULL CHECK (status IN ('open', 'taken', 'cancelled')),
    taken_by_worker_id BLOB REFERENCES workers(id),
    created_at         TEXT NOT NULL,
    updated_at         TEXT NOT NULL
);
CREATE INDEX shift_drops_org_status ON shift_drops (organization_id, status);
CREATE UNIQUE INDEX shift_drops_one_open ON shift_drops (shift_id, worker_id) WHERE status = 'open';

CREATE TABLE shift_swaps (
    id                  BLOB PRIMARY KEY,
    organization_id     BLOB NOT NULL REFERENCES organizations(id),
    requester_shift_id  BLOB NOT NULL REFERENCES shifts(id),
    requester_worker_id BLOB NOT NULL REFERENCES workers(id),
    target_shift_id     BLOB NOT NULL REFERENCES shifts(id),
    target_worker_id    BLOB NOT NULL REFERENCES workers(id),
    status              TEXT NOT NULL CHECK (status IN ('proposed', 'accepted', 'completed', 'cancelled')),
    decided_by          BLOB REFERENCES users(id),
    completed_at        TEXT,
    created_at          TEXT NOT NULL,
    updated_at          TEXT NOT NULL
);
CREATE INDEX shift_swaps_org_status ON shift_swaps (organization_id, status);
CREATE INDEX shift_swaps_requester_shift ON shift_swaps (organization_id, requester_shift_id);
CREATE INDEX shift_swaps_target_shift ON shift_swaps (organization_id, target_shift_id);
