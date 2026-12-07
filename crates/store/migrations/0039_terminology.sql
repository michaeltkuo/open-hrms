-- WP-508: per-organization overrides for renamable UI terms (see hrms_core::terminology::TERMS).
-- A missing row means the default term applies.

CREATE TABLE org_terms (
    organization_id BLOB NOT NULL REFERENCES organizations(id),
    key             TEXT NOT NULL CHECK (key IN ('worker', 'employee', 'contractor', 'event', 'shift',
                        'job_role', 'department', 'work_location', 'legal_employer',
                        'contracting_entity', 'manager', 'offer')),
    singular        TEXT NOT NULL,
    plural          TEXT NOT NULL,
    PRIMARY KEY (organization_id, key)
);
