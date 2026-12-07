-- WP-408: year-end center and 1099-NEC export (DOC-3, DOC-4, DOC-5, RPT-4). One form per worker, legal employer,
-- tax year and kind. The filed document is a plain id into documents (a v0.1/v0.2 table). Pay and contractor
-- payment data are read at prepare time, not referenced by foreign key (rule 2 in v0.3-v0.5-design.md).

CREATE TABLE year_end_forms (
    id                  BLOB PRIMARY KEY,
    organization_id     BLOB NOT NULL REFERENCES organizations(id),
    tax_year            INTEGER NOT NULL CHECK (tax_year BETWEEN 2000 AND 2100),
    legal_employer_id   BLOB NOT NULL REFERENCES legal_employers(id),
    worker_id           BLOB NOT NULL REFERENCES workers(id),
    kind                TEXT NOT NULL CHECK (kind IN ('w2', 'nec1099')),
    status              TEXT NOT NULL CHECK (status IN ('not_started', 'data_ready', 'filed', 'delivered', 'corrected')),
    box1_or_wages_cents INTEGER NOT NULL DEFAULT 0,
    document_id         BLOB REFERENCES documents(id),
    notes               TEXT,
    updated_by          BLOB NOT NULL,
    created_at          TEXT NOT NULL,
    updated_at          TEXT NOT NULL,
    UNIQUE (organization_id, tax_year, legal_employer_id, worker_id, kind)
);
CREATE INDEX year_end_forms_worker ON year_end_forms (organization_id, worker_id, tax_year);
CREATE INDEX year_end_forms_year ON year_end_forms (organization_id, tax_year, legal_employer_id);
