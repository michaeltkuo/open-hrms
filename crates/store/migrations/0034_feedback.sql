-- WP-501: feedback notes, one-on-ones, goals and goal check-ins.
-- shift_id and event_id are plain ids (no foreign keys into v0.3-v0.5 tables); they are checked in code.

CREATE TABLE feedback_notes (
    id              BLOB PRIMARY KEY,
    organization_id BLOB NOT NULL REFERENCES organizations(id),
    worker_id       BLOB NOT NULL REFERENCES workers(id),
    author_user_id  BLOB NOT NULL REFERENCES users(id),
    kind            TEXT NOT NULL CHECK (kind IN ('praise', 'coaching', 'observation', 'contractor_performance')),
    visibility      TEXT NOT NULL CHECK (visibility IN ('private', 'shared', 'hr_only')),
    body            TEXT NOT NULL,
    shift_id        BLOB,
    event_id        BLOB,
    created_at      TEXT NOT NULL,
    updated_at      TEXT NOT NULL
);
CREATE INDEX feedback_notes_worker ON feedback_notes (organization_id, worker_id, created_at);

CREATE TABLE one_on_ones (
    id               BLOB PRIMARY KEY,
    organization_id  BLOB NOT NULL REFERENCES organizations(id),
    worker_id        BLOB NOT NULL REFERENCES workers(id),
    manager_user_id  BLOB NOT NULL REFERENCES users(id),
    held_on          TEXT NOT NULL,
    notes            TEXT NOT NULL DEFAULT '',
    shared           INTEGER NOT NULL DEFAULT 0,
    action_items     TEXT NOT NULL DEFAULT '[]',
    next_on          TEXT,
    created_at       TEXT NOT NULL,
    updated_at       TEXT NOT NULL
);
CREATE INDEX one_on_ones_worker ON one_on_ones (organization_id, worker_id, held_on);

CREATE TABLE goals (
    id              BLOB PRIMARY KEY,
    organization_id BLOB NOT NULL REFERENCES organizations(id),
    worker_id       BLOB NOT NULL REFERENCES workers(id),
    title           TEXT NOT NULL,
    description     TEXT,
    due             TEXT,
    status          TEXT NOT NULL CHECK (status IN ('active', 'achieved', 'dropped')),
    created_by      BLOB NOT NULL REFERENCES users(id),
    created_at      TEXT NOT NULL,
    updated_at      TEXT NOT NULL
);
CREATE INDEX goals_worker ON goals (organization_id, worker_id);

CREATE TABLE goal_check_ins (
    id               BLOB PRIMARY KEY,
    organization_id  BLOB NOT NULL REFERENCES organizations(id),
    goal_id          BLOB NOT NULL REFERENCES goals(id),
    author_user_id   BLOB NOT NULL REFERENCES users(id),
    note             TEXT NOT NULL,
    progress_percent INTEGER NOT NULL CHECK (progress_percent BETWEEN 0 AND 100),
    at               TEXT NOT NULL
);
CREATE INDEX goal_check_ins_goal ON goal_check_ins (organization_id, goal_id, at);
