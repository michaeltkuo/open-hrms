-- WP-104: personnel actions (dated, approved employment changes).

CREATE TABLE personnel_actions (
    id              BLOB PRIMARY KEY,
    organization_id BLOB NOT NULL REFERENCES organizations(id),
    worker_id       BLOB NOT NULL REFERENCES workers(id),
    action_type     TEXT NOT NULL CHECK (action_type IN ('hire', 'rehire', 'pay_change', 'role_change', 'promotion',
                                                         'transfer', 'manager_change', 'type_change', 'leave_start',
                                                         'leave_return', 'termination', 'profile_change')),
    effective_date  TEXT NOT NULL,
    reason_code     TEXT NOT NULL,
    notes           TEXT,
    change          TEXT NOT NULL DEFAULT '{}',
    status          TEXT NOT NULL CHECK (status IN ('pending', 'approved', 'rejected', 'applied', 'cancelled')),
    requested_by    BLOB NOT NULL,
    approved_by     BLOB,
    decided_at      TEXT,
    applied_at      TEXT,
    decision_note   TEXT,
    created_at      TEXT NOT NULL,
    updated_at      TEXT NOT NULL
);
CREATE INDEX personnel_actions_org ON personnel_actions (organization_id);
CREATE INDEX personnel_actions_worker ON personnel_actions (organization_id, worker_id, effective_date);
CREATE INDEX personnel_actions_due ON personnel_actions (organization_id, status, effective_date);
