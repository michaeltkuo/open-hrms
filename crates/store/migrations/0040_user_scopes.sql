-- WP-509: scoped permissions for managers (PLT-2). Extra workers a scoped user may act on,
-- matched by department, work location or legal employer. The ref_id must exist in the
-- same organization; the service checks that (the column has no foreign key because it
-- points at one of three tables).

CREATE TABLE user_scopes (
    id              BLOB PRIMARY KEY,
    organization_id BLOB NOT NULL REFERENCES organizations(id),
    user_id         BLOB NOT NULL REFERENCES users(id),
    kind            TEXT NOT NULL CHECK (kind IN ('department', 'work_location', 'legal_employer')),
    ref_id          BLOB NOT NULL,
    created_at      TEXT NOT NULL,
    UNIQUE (user_id, kind, ref_id)
);
CREATE INDEX user_scopes_org ON user_scopes (organization_id);
