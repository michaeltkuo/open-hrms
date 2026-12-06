-- WP-401: time off types, accrual policies, holidays and the balance ledger (PTO-1, PTO-2, PTO-4).
-- Balances are not stored: they are the sum of `time_off_ledger.minutes` up to a date.

CREATE TABLE time_off_types (
    id              BLOB PRIMARY KEY,
    organization_id BLOB NOT NULL REFERENCES organizations(id),
    name            TEXT NOT NULL,
    code            TEXT NOT NULL,
    paid            INTEGER NOT NULL DEFAULT 1,
    tracks_balance  INTEGER NOT NULL DEFAULT 1,
    active          INTEGER NOT NULL DEFAULT 1,
    created_at      TEXT NOT NULL,
    updated_at      TEXT NOT NULL
);
CREATE UNIQUE INDEX time_off_types_code ON time_off_types (organization_id, code);

CREATE TABLE time_off_policies (
    id                  BLOB PRIMARY KEY,
    organization_id     BLOB NOT NULL REFERENCES organizations(id),
    type_id             BLOB NOT NULL REFERENCES time_off_types(id),
    name                TEXT NOT NULL,
    worker_types        TEXT NOT NULL,            -- JSON array: "employee" and/or "contractor"
    location_ids        TEXT NOT NULL,            -- JSON array of work location ids; [] = all
    accrual_method      TEXT NOT NULL CHECK (accrual_method IN ('per_hour_worked', 'per_pay_period', 'annual_grant', 'none')),
    accrual_minutes     INTEGER,                  -- per_hour_worked: minutes per hour; others: minutes
    accrual_grant_month INTEGER,
    accrual_grant_day   INTEGER,
    cap_minutes         INTEGER,
    carryover_minutes   INTEGER,
    waiting_days        INTEGER NOT NULL DEFAULT 0,
    active              INTEGER NOT NULL DEFAULT 1,
    created_at          TEXT NOT NULL,
    updated_at          TEXT NOT NULL
);
CREATE INDEX time_off_policies_org ON time_off_policies (organization_id, type_id);

CREATE TABLE holidays (
    id                BLOB PRIMARY KEY,
    organization_id   BLOB NOT NULL REFERENCES organizations(id),
    legal_employer_id BLOB REFERENCES legal_employers(id),   -- NULL = every employer
    date              TEXT NOT NULL,
    name              TEXT NOT NULL,
    paid              INTEGER NOT NULL DEFAULT 1
);
-- One holiday per date and scope. NULL scope is mapped to the nil UUID so it is unique too.
CREATE UNIQUE INDEX holidays_unique ON holidays (
    organization_id,
    IFNULL(legal_employer_id, X'00000000000000000000000000000000'),
    date
);

CREATE TABLE time_off_ledger (
    id              BLOB PRIMARY KEY,
    organization_id BLOB NOT NULL REFERENCES organizations(id),
    worker_id       BLOB NOT NULL REFERENCES workers(id),
    type_id         BLOB NOT NULL REFERENCES time_off_types(id),
    date            TEXT NOT NULL,
    minutes         INTEGER NOT NULL,
    kind            TEXT NOT NULL CHECK (kind IN ('accrual', 'grant', 'used', 'adjustment', 'carryover', 'expired')),
    reference       TEXT,
    note            TEXT,
    created_by      BLOB NOT NULL,
    created_at      TEXT NOT NULL
);
CREATE INDEX time_off_ledger_balance ON time_off_ledger (organization_id, worker_id, type_id, date);
