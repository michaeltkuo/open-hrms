-- WP-301: pay schedules and pay periods (PRL-1).

CREATE TABLE pay_schedules (
    id                  BLOB PRIMARY KEY,
    organization_id     BLOB NOT NULL REFERENCES organizations(id),
    legal_employer_id   BLOB NOT NULL REFERENCES legal_employers(id),
    name                TEXT NOT NULL,
    frequency           TEXT NOT NULL CHECK (frequency IN ('weekly', 'biweekly', 'semi_monthly', 'monthly')),
    anchor_start        TEXT NOT NULL,
    pay_day_offset_days INTEGER NOT NULL CHECK (pay_day_offset_days BETWEEN 0 AND 31),
    active              INTEGER NOT NULL DEFAULT 1,
    created_at          TEXT NOT NULL,
    updated_at          TEXT NOT NULL
);
CREATE INDEX pay_schedules_org ON pay_schedules (organization_id);

CREATE TABLE pay_periods (
    id              BLOB PRIMARY KEY,
    organization_id BLOB NOT NULL REFERENCES organizations(id),
    schedule_id     BLOB NOT NULL REFERENCES pay_schedules(id),
    start_date      TEXT NOT NULL,
    end_date        TEXT NOT NULL,
    pay_date        TEXT NOT NULL,
    status          TEXT NOT NULL DEFAULT 'open' CHECK (status IN ('open', 'closed')),
    created_at      TEXT NOT NULL,
    UNIQUE (schedule_id, start_date)
);
CREATE INDEX pay_periods_org ON pay_periods (organization_id);
