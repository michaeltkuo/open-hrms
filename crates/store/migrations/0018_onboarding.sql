-- WP-211: onboarding checklists and tasks. Form answers are encrypted (data_enc).
CREATE TABLE onboarding_checklists (
    id              BLOB PRIMARY KEY,
    organization_id BLOB NOT NULL REFERENCES organizations(id),
    worker_id       BLOB NOT NULL REFERENCES workers(id),
    status          TEXT NOT NULL CHECK (status IN ('open', 'complete', 'cancelled')),
    start_date      TEXT NOT NULL,
    state           TEXT NOT NULL,
    created_by      BLOB NOT NULL,
    created_at      TEXT NOT NULL,
    completed_at    TEXT
);
CREATE INDEX onboarding_checklists_worker ON onboarding_checklists (organization_id, worker_id, status);

CREATE TABLE onboarding_tasks (
    id              BLOB PRIMARY KEY,
    organization_id BLOB NOT NULL REFERENCES organizations(id),
    checklist_id    BLOB NOT NULL REFERENCES onboarding_checklists(id),
    worker_id       BLOB NOT NULL REFERENCES workers(id),
    position        INTEGER NOT NULL,
    key             TEXT NOT NULL,
    title           TEXT NOT NULL,
    kind            TEXT NOT NULL CHECK (kind IN ('form', 'upload', 'acknowledgement', 'employer', 'custom')),
    assignee        TEXT NOT NULL CHECK (assignee IN ('worker', 'employer')),
    required        INTEGER NOT NULL DEFAULT 1,
    due_date        TEXT,
    form_key        TEXT,
    policy_id       BLOB,
    document_id     BLOB REFERENCES documents(id),
    data_enc        BLOB,
    status          TEXT NOT NULL CHECK (status IN ('open', 'done', 'waived')),
    completed_by    BLOB,
    completed_at    TEXT,
    note            TEXT,
    source          TEXT,
    created_at      TEXT NOT NULL,
    updated_at      TEXT NOT NULL
);
CREATE INDEX onboarding_tasks_checklist ON onboarding_tasks (checklist_id, position);
CREATE INDEX onboarding_tasks_due ON onboarding_tasks (organization_id, status, due_date);
CREATE INDEX onboarding_tasks_policy ON onboarding_tasks (worker_id, policy_id, status);
