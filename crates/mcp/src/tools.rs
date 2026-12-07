//! The MCP tool table (WP-106). Each tool maps to one HTTP route.
//!
//! Arguments named in a route's `{placeholder}` fill the path. The remaining arguments
//! become the JSON body for POST/PATCH/PUT, or the query string for GET. Nullable fields
//! are cleared by sending `null` in a PATCH.
use serde_json::{Value, json};

/// The HTTP route behind a tool. Paths are relative to `/api/v1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    Get(&'static str),
    Post(&'static str),
    Patch(&'static str),
    Put(&'static str),
}

/// One tool advertised over `tools/list`.
pub struct ToolDef {
    pub name: &'static str,
    pub description: &'static str,
    /// Builds the tool's JSON Schema (`inputSchema`).
    pub schema: fn() -> Value,
    pub call: Route,
}

impl ToolDef {
    /// Arguments sent with every call regardless of what the caller passed.
    pub fn forced_args(&self) -> Vec<(&'static str, Value)> {
        match self.name {
            "import_workers_dry_run" => vec![("dry_run", Value::Bool(true))],
            "list_open_offboarding" => vec![("status", Value::String("open".into()))],
            _ => Vec::new(),
        }
    }
}

const PAY_BASIS: &[&str] = &[
    "hourly",
    "per_event",
    "per_shift",
    "daily",
    "salary",
    "project_fee",
];
const ELIGIBILITY: &[&str] = &["employees", "contractors", "both"];
const EEO1: &[&str] = &[
    "executive_senior_officials",
    "first_mid_officials",
    "professionals",
    "technicians",
    "sales_workers",
    "administrative_support",
    "craft_workers",
    "operatives",
    "laborers_helpers",
    "service_workers",
];
const WORKER_STATUS: &[&str] = &[
    "candidate",
    "onboarding",
    "active",
    "inactive",
    "terminated",
];
const WORKER_TYPE: &[&str] = &["employee", "contractor"];
const FLSA_STATUS: &[&str] = &["non_exempt", "exempt"];
const CONTRACTOR_ENTITY: &[&str] = &["individual", "business"];
const CUSTOM_ENTITY: &[&str] = &["worker", "event", "shift", "agreement"];
const EVENT_STATUS: &[&str] = &["draft", "confirmed"];
const FILL_METHOD: &[&str] = &["assign", "claim", "request"];
const REQUEST_STATUS: &[&str] = &["pending", "approved", "declined", "withdrawn"];
const TIMESHEET_STATUS: &[&str] = &["draft", "submitted", "approved", "locked"];
const WORK_LOG_STATUS: &[&str] = &["submitted", "approved", "rejected", "paid"];
const AGREEMENT_PAY_BASIS: &[&str] = &[
    "hourly",
    "per_event",
    "per_shift",
    "daily",
    "salary",
    "project_fee",
    "per_unit",
    "commission",
];
const COMMISSION_BASE: &[&str] = &["booked", "collected"];
const TEMPLATE_KIND: &[&str] = &["offer_letter", "contractor_agreement"];
const OFFER_STATUS: &[&str] = &["draft", "sent", "accepted", "declined", "expired", "void"];
const PENDING_STATUS: &[&str] = &["pending", "approved", "rejected", "failed"];
const DOCUMENT_CATEGORY: &[&str] = &[
    "offer_letter",
    "contractor_agreement",
    "tax_form",
    "i9",
    "identity",
    "certificate_of_insurance",
    "business_license",
    "policy",
    "medical",
    "certification",
    "other",
];
const ACTION_TYPE: &[&str] = &[
    "hire",
    "rehire",
    "pay_change",
    "role_change",
    "promotion",
    "transfer",
    "manager_change",
    "type_change",
    "leave_start",
    "leave_return",
    "termination",
    "profile_change",
];
const ACTION_STATUS: &[&str] = &[
    "pending",
    "approved",
    "rejected",
    "applied",
    "cancelled",
    "failed",
];
const ASSIGNEE: &[&str] = &["worker", "employer"];
const TIME_OFF_STATUS: &[&str] = &["pending", "approved", "denied", "cancelled"];
const PAY_RUN_STATUS: &[&str] = &["draft", "review", "locked", "exported"];
const INPUT_STATUS: &[&str] = &["submitted", "approved", "rejected", "included"];
const INPUT_KIND: &[&str] = &[
    "commission_sale",
    "units",
    "bonus",
    "reimbursement",
    "adjustment",
];
const PAYMENT_METHOD: &[&str] = &["ach", "check", "card", "cash", "other"];
const NOTE_KIND: &[&str] = &[
    "praise",
    "coaching",
    "observation",
    "contractor_performance",
];
const NOTE_VISIBILITY: &[&str] = &["private", "shared", "hr_only"];
const SEPARATION: &[&str] = &[
    "voluntary",
    "involuntary",
    "end_of_contract",
    "retirement",
    "death",
    "other",
];
const REPORT_NAME: &[&str] = &[
    "hours",
    "labor-cost",
    "overtime",
    "ytd-earnings",
    "onboarding",
    "headcount",
];
const REPORT_GROUP_BY: &[&str] = &["worker", "role", "location", "event", "period"];

/// Every tool, in the order `tools/list` returns them.
pub fn tools() -> Vec<ToolDef> {
    vec![
        ToolDef {
            name: "whoami",
            description: "Show the user this server acts as: name, email, access roles and organization. Call it first to see which permissions you have.",
            schema: || object(json!({}), &[]),
            call: Route::Get("/me"),
        },
        ToolDef {
            name: "list_legal_employers",
            description: "List the legal employers in the organization. A legal employer is the entity that employs people and has its own EIN and address.",
            schema: || object(json!({}), &[]),
            call: Route::Get("/legal-employers"),
        },
        ToolDef {
            name: "create_legal_employer",
            description: "Create a legal employer (the entity that employs people). Returns the new record.",
            schema: || {
                object(
                    json!({
                        "name": text("Legal name, up to 200 characters."),
                        "ein": text("Federal Employer Identification Number, formatted 12-3456789. Optional."),
                        "address": address("Mailing address of the legal employer."),
                    }),
                    &["name", "address"],
                )
            },
            call: Route::Post("/legal-employers"),
        },
        ToolDef {
            name: "update_legal_employer",
            description: "Update a legal employer by id. Send only the fields to change. Send null for ein to clear it.",
            schema: || {
                object(
                    json!({
                        "id": uuid("Id of the legal employer to update."),
                        "name": text("New legal name, up to 200 characters."),
                        "ein": text("New EIN formatted 12-3456789, or null to clear it."),
                        "address": address("Replacement address."),
                        "active": boolean("false deactivates the legal employer; true reactivates it."),
                    }),
                    &["id"],
                )
            },
            call: Route::Patch("/legal-employers/{id}"),
        },
        ToolDef {
            name: "list_work_locations",
            description: "List work locations. A work location is a place where work happens; its state decides which pay and tax rules apply.",
            schema: || object(json!({}), &[]),
            call: Route::Get("/work-locations"),
        },
        ToolDef {
            name: "create_work_location",
            description: "Create a work location under a legal employer. The time zone must be a US IANA zone such as America/New_York.",
            schema: || {
                object(
                    json!({
                        "legal_employer_id": uuid("Id of the legal employer this location belongs to."),
                        "name": text("Name of the location, for example \"Orlando Studio\"."),
                        "address": address("Street address of the location."),
                        "time_zone": text("IANA time zone, for example America/New_York or America/Los_Angeles."),
                    }),
                    &["legal_employer_id", "name", "address", "time_zone"],
                )
            },
            call: Route::Post("/work-locations"),
        },
        ToolDef {
            name: "list_job_roles",
            description: "List job roles. A job role is a kind of work, such as \"Second Shooter\" or \"Cashier\". Inactive roles are hidden unless include_inactive is true.",
            schema: || {
                object(
                    json!({ "include_inactive": boolean("Include inactive job roles. Defaults to false.") }),
                    &[],
                )
            },
            call: Route::Get("/job-roles"),
        },
        ToolDef {
            name: "create_job_role",
            description: "Create a job role. flsa_exempt_eligible may be true only when default_pay_basis is salary.",
            schema: || {
                object(
                    json!({
                        "name": text("Unique job role name (case-insensitive), up to 100 characters."),
                        "description": text("Optional description, up to 2000 characters."),
                        "default_pay_basis": choice(PAY_BASIS, "How this role is usually paid."),
                        "default_rate": integer("Suggested rate in cents, for example 2500 for $25.00. A suggestion only; must be 0 or more."),
                        "eligibility": choice(ELIGIBILITY, "Whether the role is filled by employees, contractors, or both."),
                        "workers_comp_code": text("Workers' compensation class code, digits only, up to 10 characters, for example 8810."),
                        "eeo1_category": choice(EEO1, "EEO-1 job category, for reporting."),
                        "flsa_exempt_eligible": boolean("Whether the role can be FLSA exempt. Defaults to false; true requires salary pay."),
                    }),
                    &["name", "default_pay_basis", "eligibility"],
                )
            },
            call: Route::Post("/job-roles"),
        },
        ToolDef {
            name: "update_job_role",
            description: "Update a job role by id. Send only the fields to change. Send null for description, default_rate, workers_comp_code or eeo1_category to clear them.",
            schema: || {
                object(
                    json!({
                        "id": uuid("Id of the job role to update."),
                        "name": text("New unique name, up to 100 characters."),
                        "description": text("New description, or null to clear it."),
                        "default_pay_basis": choice(PAY_BASIS, "New default pay basis."),
                        "default_rate": integer("New suggested rate in cents, or null to clear it."),
                        "eligibility": choice(ELIGIBILITY, "New eligibility."),
                        "workers_comp_code": text("New workers' compensation code (digits only), or null to clear it."),
                        "eeo1_category": choice(EEO1, "New EEO-1 category, or null to clear it."),
                        "flsa_exempt_eligible": boolean("New FLSA exempt eligibility."),
                        "active": boolean("false deactivates the job role; true reactivates it."),
                    }),
                    &["id"],
                )
            },
            call: Route::Patch("/job-roles/{id}"),
        },
        ToolDef {
            name: "list_departments",
            description: "List departments. Departments are hierarchical teams: each may have a parent department.",
            schema: || {
                object(
                    json!({ "include_inactive": boolean("Include inactive departments. Defaults to false.") }),
                    &[],
                )
            },
            call: Route::Get("/departments"),
        },
        ToolDef {
            name: "create_department",
            description: "Create a department, optionally under a parent department. Names must be unique among siblings.",
            schema: || {
                object(
                    json!({
                        "name": text("Department name, up to 100 characters."),
                        "code": text("Short code, up to 20 characters: letters, digits, - or _. Unique in the organization."),
                        "parent_id": uuid("Id of the parent department. Omit for a top-level department."),
                    }),
                    &["name"],
                )
            },
            call: Route::Post("/departments"),
        },
        ToolDef {
            name: "list_workers",
            description: "List workers (employees and contractors). All filters are optional and combine with AND.",
            schema: || {
                object(
                    json!({
                        "status": choice(WORKER_STATUS, "Only workers with this status."),
                        "worker_type": choice(WORKER_TYPE, "Only employees or only contractors."),
                        "location_id": uuid("Only workers whose home location is this work location id."),
                        "q": text("Case-insensitive text matched against first, last and preferred name, and email."),
                    }),
                    &[],
                )
            },
            call: Route::Get("/workers"),
        },
        ToolDef {
            name: "get_worker",
            description: "Get one worker's profile, employment and custom field values by id. Sensitive data (SSN/TIN, date of birth, bank details) is not returned.",
            schema: || object(json!({ "id": uuid("Id of the worker.") }), &["id"]),
            call: Route::Get("/workers/{id}"),
        },
        ToolDef {
            name: "create_worker",
            description: "Create a worker record (an employee or a contractor). Employees need flsa_status and must not have contractor_entity. Contractors need contractor_entity and must not have flsa_status. New workers start as candidates; a hire personnel action makes them active. Sensitive data cannot be set through this tool.",
            schema: || {
                object(
                    json!({
                        "legal_first_name": text("Legal first name, up to 100 characters."),
                        "legal_middle_name": text("Legal middle name, up to 100 characters."),
                        "legal_last_name": text("Legal last name, up to 100 characters."),
                        "preferred_name": text("Preferred name, up to 100 characters."),
                        "email": text("Email address. Must be unique in the organization."),
                        "phone": text("Phone number, up to 30 characters."),
                        "address": address("Home address."),
                        "custom_fields": json!({
                            "type": "object",
                            "description": "Custom field values keyed by field key, as defined by list_custom_fields."
                        }),
                        "worker_type": choice(WORKER_TYPE, "employee or contractor."),
                        "legal_employer_id": uuid("Id of the legal employer that employs or engages this worker."),
                        "home_location_id": uuid("Id of the worker's home work location."),
                        "department_id": uuid("Id of the department."),
                        "manager_id": uuid("Id of another worker who manages this worker."),
                        "flsa_status": choice(FLSA_STATUS, "Required for employees; must be omitted for contractors."),
                        "contractor_entity": choice(CONTRACTOR_ENTITY, "Required for contractors; must be omitted for employees."),
                        "business_name": text("Contractor's business name, for business contractors only."),
                        "start_date": text("Start date, YYYY-MM-DD."),
                        "end_date": text("End date, YYYY-MM-DD. Must not be before start_date."),
                    }),
                    &[
                        "legal_first_name",
                        "legal_last_name",
                        "worker_type",
                        "legal_employer_id",
                    ],
                )
            },
            call: Route::Post("/workers"),
        },
        ToolDef {
            name: "update_worker_profile",
            description: "Update a worker's profile: name, contact details, address and custom fields. Send only the fields to change; send null to clear an optional field. Employment fields (type, status, employer, pay status and dates) cannot be changed with this tool.",
            schema: || {
                object(
                    json!({
                        "id": uuid("Id of the worker to update."),
                        "legal_first_name": text("New legal first name."),
                        "legal_middle_name": text("New legal middle name, or null to clear it."),
                        "legal_last_name": text("New legal last name."),
                        "preferred_name": text("New preferred name, or null to clear it."),
                        "email": text("New email address, or null to clear it."),
                        "phone": text("New phone number, or null to clear it."),
                        "address": address("Replacement home address, or null to clear it."),
                        "custom_fields": json!({
                            "type": "object",
                            "description": "Custom field values keyed by field key."
                        }),
                    }),
                    &["id"],
                )
            },
            call: Route::Patch("/workers/{id}"),
        },
        ToolDef {
            name: "list_custom_fields",
            description: "List custom field definitions. These are the extra fields admins define on records; use their keys in custom_fields.",
            schema: || {
                object(
                    json!({
                        "entity": choice(CUSTOM_ENTITY, "Only fields for this kind of record."),
                        "include_inactive": boolean("Include inactive fields. Defaults to false."),
                    }),
                    &[],
                )
            },
            call: Route::Get("/custom-fields"),
        },
        ToolDef {
            name: "get_audit_log",
            description: "Read the audit log, newest first. Every change in the organization is recorded here, with who made it and the before and after values.",
            schema: || {
                object(
                    json!({
                        "entity_type": text("Only entries for this record type, for example worker, legal_employer or job_role."),
                        "entity_id": uuid("Only entries for this record id."),
                        "limit": integer("Maximum number of entries to return."),
                    }),
                    &[],
                )
            },
            call: Route::Get("/audit"),
        },
        ToolDef {
            name: "list_pay_periods",
            description: "List the pay periods of one pay schedule. Give from and to to limit the range; both are inclusive work dates.",
            schema: || {
                object(
                    json!({
                        "schedule_id": uuid("Id of the pay schedule."),
                        "from": date("Start of the range, YYYY-MM-DD, inclusive."),
                        "to": date("End of the range, YYYY-MM-DD, inclusive."),
                    }),
                    &["schedule_id", "from", "to"],
                )
            },
            call: Route::Get("/pay-schedules/{schedule_id}/periods"),
        },
        ToolDef {
            name: "list_events",
            description: "List events (multi-day bookings such as a wedding or a conference) that overlap the date range.",
            schema: || {
                object(
                    json!({
                        "from": date("Start of the range, YYYY-MM-DD."),
                        "to": date("End of the range, YYYY-MM-DD."),
                    }),
                    &[],
                )
            },
            call: Route::Get("/events"),
        },
        ToolDef {
            name: "get_event",
            description: "Get one event by id, with its custom field values.",
            schema: || object(json!({ "id": uuid("Id of the event.") }), &["id"]),
            call: Route::Get("/events/{id}"),
        },
        ToolDef {
            name: "create_event",
            description: "Create an event: a named booking that spans one or more days and holds shifts. Starts as a draft.",
            schema: || {
                object(
                    json!({
                        "name": text("Event name, for example \"Smith Wedding\"."),
                        "location_id": uuid("Id of the work location where the event happens."),
                        "starts_on": date("First day of the event, YYYY-MM-DD."),
                        "ends_on": date("Last day of the event, YYYY-MM-DD. Must not be before starts_on."),
                        "notes": text("Free-form notes."),
                        "custom_fields": json!({
                            "type": "object",
                            "description": "Custom field values keyed by field key, as defined by list_custom_fields with entity event."
                        }),
                    }),
                    &["name", "starts_on", "ends_on"],
                )
            },
            call: Route::Post("/events"),
        },
        ToolDef {
            name: "update_event",
            description: "Update an event by id. Send only the fields to change. Send null for location_id or notes to clear them. To cancel an event, use the API's cancel action, not this tool.",
            schema: || {
                object(
                    json!({
                        "id": uuid("Id of the event to update."),
                        "name": text("New event name."),
                        "location_id": text("New work location id, or null to clear it."),
                        "starts_on": date("New first day, YYYY-MM-DD."),
                        "ends_on": date("New last day, YYYY-MM-DD."),
                        "notes": text("New notes, or null to clear them."),
                        "custom_fields": json!({
                            "type": "object",
                            "description": "Custom field values to merge into the stored values, keyed by field key."
                        }),
                        "status": choice(EVENT_STATUS, "draft or confirmed."),
                    }),
                    &["id"],
                )
            },
            call: Route::Patch("/events/{id}"),
        },
        ToolDef {
            name: "list_shifts",
            description: "List shifts. Filter by date range (from and to, inclusive), by event, or by worker. All filters are optional and combine with AND.",
            schema: || {
                object(
                    json!({
                        "from": date("Start of the range, YYYY-MM-DD, inclusive."),
                        "to": date("End of the range, YYYY-MM-DD, inclusive."),
                        "event_id": uuid("Only shifts of this event."),
                        "worker_id": uuid("Only shifts this worker is assigned to."),
                    }),
                    &[],
                )
            },
            call: Route::Get("/shifts"),
        },
        ToolDef {
            name: "create_shift",
            description: "Create a shift: a slot of work at one location for one role, optionally within an event. Starts as a draft until published. fill_method assign means a manager picks workers; claim and request let workers take the slot on the shift board.",
            schema: || {
                object(
                    json!({
                        "event_id": uuid("Id of the event this shift belongs to. Omit for a shift outside any event."),
                        "location_id": uuid("Id of the work location."),
                        "role_id": uuid("Id of the job role worked on this shift."),
                        "starts_at": datetime("Start of the shift, RFC 3339 with a time zone, for example 2026-06-13T14:00:00-04:00."),
                        "ends_at": datetime("End of the shift, RFC 3339 with a time zone. Must be after starts_at."),
                        "unpaid_break_minutes": integer("Unpaid break minutes in the shift, 0 or more."),
                        "headcount": integer("Number of workers needed. At least 1."),
                        "fill_method": choice(FILL_METHOD, "How the shift is filled. Defaults to assign."),
                        "notes": text("Free-form notes."),
                    }),
                    &["location_id", "role_id", "starts_at", "ends_at"],
                )
            },
            call: Route::Post("/shifts"),
        },
        ToolDef {
            name: "update_shift",
            description: "Update a shift by id. Send only the fields to change. Send null for event_id or notes to clear them.",
            schema: || {
                object(
                    json!({
                        "id": uuid("Id of the shift to update."),
                        "event_id": text("New event id, or null to detach the shift from its event."),
                        "location_id": uuid("New work location id."),
                        "role_id": uuid("New job role id."),
                        "starts_at": datetime("New start, RFC 3339 with a time zone."),
                        "ends_at": datetime("New end, RFC 3339 with a time zone."),
                        "unpaid_break_minutes": integer("New unpaid break minutes, 0 or more."),
                        "headcount": integer("New number of workers needed. At least 1."),
                        "fill_method": choice(FILL_METHOD, "New fill method."),
                        "notes": text("New notes, or null to clear them."),
                    }),
                    &["id"],
                )
            },
            call: Route::Patch("/shifts/{id}"),
        },
        ToolDef {
            name: "publish_shifts",
            description: "Publish draft shifts by id so workers can see them and be assigned. Returns the published shifts.",
            schema: || {
                object(
                    json!({ "ids": uuid_list("Ids of the shifts to publish.") }),
                    &["ids"],
                )
            },
            call: Route::Post("/shifts/publish"),
        },
        ToolDef {
            name: "assign_shift",
            description: "Assign a worker to a shift. The result lists any scheduling conflicts as warnings. When a conflict blocks the assignment, the call fails with 409 and the reason.",
            schema: || {
                object(
                    json!({
                        "id": uuid("Id of the shift."),
                        "worker_id": uuid("Id of the worker to assign."),
                    }),
                    &["id", "worker_id"],
                )
            },
            call: Route::Post("/shifts/{id}/assign"),
        },
        ToolDef {
            name: "unassign_shift",
            description: "Remove a worker from a shift.",
            schema: || {
                object(
                    json!({
                        "id": uuid("Id of the shift."),
                        "worker_id": uuid("Id of the worker to remove."),
                    }),
                    &["id", "worker_id"],
                )
            },
            call: Route::Post("/shifts/{id}/unassign"),
        },
        ToolDef {
            name: "offer_shift",
            description: "Offer a shift to one or more workers, who may accept or decline it. Use it for a shift whose fill method is assign.",
            schema: || {
                object(
                    json!({
                        "id": uuid("Id of the shift to offer."),
                        "worker_ids": uuid_list("Ids of the workers to offer the shift to."),
                    }),
                    &["id", "worker_ids"],
                )
            },
            call: Route::Post("/shifts/{id}/offer"),
        },
        ToolDef {
            name: "list_shift_requests",
            description: "List workers' requests for shifts on the shift board. Filter by status, for example pending to see requests waiting for a decision.",
            schema: || {
                object(
                    json!({ "status": choice(REQUEST_STATUS, "Only requests with this status.") }),
                    &[],
                )
            },
            call: Route::Get("/shift-requests"),
        },
        ToolDef {
            name: "list_time_entries",
            description: "List time entries (clocked work periods) for a date range. Dates are work dates, inclusive. Filter by worker with worker_id.",
            schema: || {
                object(
                    json!({
                        "worker_id": uuid("Only entries of this worker."),
                        "from": date("First work date, YYYY-MM-DD, inclusive."),
                        "to": date("Last work date, YYYY-MM-DD, inclusive."),
                    }),
                    &["from", "to"],
                )
            },
            call: Route::Get("/time-entries"),
        },
        ToolDef {
            name: "create_time_entry",
            description: "Create a time entry for a missed punch: work that was done but not clocked. A reason is required and is kept in the audit log. clock_out must be after clock_in.",
            schema: || {
                object(
                    json!({
                        "worker_id": uuid("Id of the worker who did the work."),
                        "role_id": uuid("Id of the job role worked."),
                        "location_id": uuid("Id of the work location. Defaults to the worker's home location."),
                        "shift_id": uuid("Id of the shift this work fills, if any."),
                        "clock_in": datetime("When work started, RFC 3339 with a time zone."),
                        "clock_out": datetime("When work ended, RFC 3339 with a time zone."),
                        "breaks": breaks("Breaks taken during the work. Omit if there were none."),
                        "notes": text("Free-form notes."),
                        "reason": text("Why the entry is being added, for example \"Forgot to clock in; confirmed by manager\"."),
                    }),
                    &["worker_id", "role_id", "clock_in", "clock_out", "reason"],
                )
            },
            call: Route::Post("/time-entries"),
        },
        ToolDef {
            name: "list_timesheets",
            description: "List timesheets: one per worker per pay period, with their status. Filter by pay period and status, for example submitted to see timesheets waiting for approval.",
            schema: || {
                object(
                    json!({
                        "period_id": uuid("Only timesheets for this pay period id."),
                        "status": choice(TIMESHEET_STATUS, "Only timesheets with this status."),
                    }),
                    &[],
                )
            },
            call: Route::Get("/timesheets"),
        },
        ToolDef {
            name: "approve_timesheet",
            description: "Approve a submitted timesheet by id. Approved timesheets feed pay runs.",
            schema: || object(json!({ "id": uuid("Id of the timesheet.") }), &["id"]),
            call: Route::Post("/timesheets/{id}/approve"),
        },
        ToolDef {
            name: "list_work_logs",
            description: "List work logs: records of work done that are not clocked, such as a deliverable or a count of items. Filter by status, for example submitted to see logs waiting for approval, or by worker.",
            schema: || {
                object(
                    json!({
                        "status": choice(WORK_LOG_STATUS, "Only work logs with this status."),
                        "worker_id": uuid("Only work logs of this worker."),
                    }),
                    &[],
                )
            },
            call: Route::Get("/work-logs"),
        },
        ToolDef {
            name: "approve_work_log",
            description: "Approve a submitted work log by id. An optional note is kept with the decision.",
            schema: || {
                object(
                    json!({
                        "id": uuid("Id of the work log."),
                        "note": text("Optional note for the record."),
                    }),
                    &["id"],
                )
            },
            call: Route::Post("/work-logs/{id}/approve"),
        },
        ToolDef {
            name: "get_minimum_wage",
            description: "Look up the minimum wage in force for a US state on a date (default today). Returns the minimum in cents, the tipped minimum in cents and the date the rule took effect.",
            schema: || {
                object(
                    json!({
                        "state": text("Two-letter US state code, for example FL."),
                        "date": date("Date to check, YYYY-MM-DD. Defaults to today."),
                    }),
                    &["state"],
                )
            },
            call: Route::Get("/rules/minimum-wage"),
        },
        ToolDef {
            name: "get_onboarding_requirements",
            description: "List the onboarding requirements that apply to a new hire, for a worker type in a state, given the employer's headcount.",
            schema: || {
                object(
                    json!({
                        "worker_type": choice(WORKER_TYPE, "employee or contractor."),
                        "state": text("Two-letter US state code, for example GA."),
                        "employee_count": integer("Number of employees the employer has, 0 or more."),
                    }),
                    &["worker_type", "state", "employee_count"],
                )
            },
            call: Route::Get("/rules/onboarding"),
        },
        ToolDef {
            name: "list_notifications",
            description: "List your own in-app notifications. Set unread to true to see only the unread ones.",
            schema: || {
                object(
                    json!({ "unread": boolean("true returns only unread notifications. Defaults to false.") }),
                    &[],
                )
            },
            call: Route::Get("/notifications"),
        },
        ToolDef {
            name: "list_agreements",
            description: "List a worker's pay agreement versions. Each version is one set of pay terms with its effective date.",
            schema: || {
                object(
                    json!({ "worker_id": uuid("Id of the worker.") }),
                    &["worker_id"],
                )
            },
            call: Route::Get("/workers/{worker_id}/agreements"),
        },
        ToolDef {
            name: "create_agreement",
            description: "Save a new pay agreement version for a worker. Earlier versions are never changed. Returns the saved agreement and warnings: terms that may breach wage law or a classification rule. Warnings never block saving, so tell the user about any that come back.",
            schema: || {
                object(
                    json!({
                        "worker_id": uuid("Id of the worker the agreement is for."),
                        "effective_date": date("Date the terms take effect, YYYY-MM-DD."),
                        "lines": pay_lines("Pay lines: one per basis, optionally per job role. At least one line."),
                        "notes": text("Free-form notes about this version."),
                    }),
                    &["worker_id", "effective_date", "lines"],
                )
            },
            call: Route::Post("/workers/{worker_id}/agreements"),
        },
        ToolDef {
            name: "check_pay_terms",
            description: "Check pay terms for a worker type, state and date without saving them. Returns errors (fields to fix) and warnings (terms that may breach wage law or a classification rule; they never block saving).",
            schema: || {
                object(
                    json!({
                        "worker_type": choice(WORKER_TYPE, "employee or contractor."),
                        "flsa_status": choice(FLSA_STATUS, "Employees only: non_exempt or exempt."),
                        "state": text("Two-letter US state code where the work happens."),
                        "date": date("Date the terms would take effect, YYYY-MM-DD."),
                        "lines": pay_lines("Pay lines to check."),
                    }),
                    &["worker_type", "state", "date", "lines"],
                )
            },
            call: Route::Post("/agreements/check"),
        },
        ToolDef {
            name: "list_templates",
            description: "List document templates for offer letters and contractor agreements. Filter by kind: offer_letter or contractor_agreement.",
            schema: || {
                object(
                    json!({ "kind": choice(TEMPLATE_KIND, "Only templates of this kind.") }),
                    &[],
                )
            },
            call: Route::Get("/templates"),
        },
        ToolDef {
            name: "list_offers",
            description: "List offers, optionally filtered by status: draft, sent, accepted, declined, expired or void.",
            schema: || {
                object(
                    json!({ "status": choice(OFFER_STATUS, "Only offers with this status.") }),
                    &[],
                )
            },
            call: Route::Get("/offers"),
        },
        ToolDef {
            name: "get_offer",
            description: "Get one offer by id: the candidate, pay terms, template and dates.",
            schema: || object(json!({ "id": uuid("Id of the offer.") }), &["id"]),
            call: Route::Get("/offers/{id}"),
        },
        ToolDef {
            name: "create_offer",
            description: "Create an offer for a candidate as a draft. Send it later with send_offer. The template must match the worker type: a contractor needs a contractor_agreement template, an employee an offer_letter template (see list_templates).",
            schema: || {
                object(
                    json!({
                        "candidate_first_name": text("Candidate's first name."),
                        "candidate_last_name": text("Candidate's last name."),
                        "candidate_email": text("Candidate's email address."),
                        "worker_type": choice(WORKER_TYPE, "employee or contractor."),
                        "flsa_status": choice(FLSA_STATUS, "Employees only: non_exempt or exempt."),
                        "contractor_entity": choice(CONTRACTOR_ENTITY, "Contractors only: individual or business."),
                        "business_name": text("Contractor's business name, for business contractors only."),
                        "legal_employer_id": uuid("Id of the legal employer that will employ or engage the worker."),
                        "home_location_id": uuid("Id of the worker's home work location."),
                        "department_id": uuid("Id of the department."),
                        "manager_id": uuid("Id of the worker's manager."),
                        "template_id": uuid("Id of the offer letter or contractor agreement template to use."),
                        "role_ids": uuid_list("Ids of the job roles offered."),
                        "pay_lines": pay_lines("Pay lines of the offer."),
                        "start_date": date("Proposed start date, YYYY-MM-DD."),
                        "expires_on": date("Date the offer expires, YYYY-MM-DD."),
                        "custom_clauses": text("Extra clauses to add to the letter. Optional."),
                    }),
                    &[
                        "candidate_first_name",
                        "candidate_last_name",
                        "candidate_email",
                        "worker_type",
                        "legal_employer_id",
                        "template_id",
                        "start_date",
                        "expires_on",
                    ],
                )
            },
            call: Route::Post("/offers"),
        },
        ToolDef {
            name: "update_offer",
            description: "Update a draft offer by id. Send only the fields to change. Only drafts can be changed. Send null for flsa_status, contractor_entity, business_name, home_location_id, department_id, manager_id or custom_clauses to clear them.",
            schema: || {
                object(
                    json!({
                        "id": uuid("Id of the draft offer to update."),
                        "candidate_first_name": text("New candidate first name."),
                        "candidate_last_name": text("New candidate last name."),
                        "candidate_email": text("New candidate email address."),
                        "worker_type": choice(WORKER_TYPE, "New worker type."),
                        "flsa_status": choice(FLSA_STATUS, "New FLSA status, or null to clear it."),
                        "contractor_entity": choice(CONTRACTOR_ENTITY, "New contractor entity, or null to clear it."),
                        "business_name": text("New business name, or null to clear it."),
                        "legal_employer_id": uuid("New legal employer id."),
                        "home_location_id": uuid("New home location id, or null to clear it."),
                        "department_id": uuid("New department id, or null to clear it."),
                        "manager_id": uuid("New manager id, or null to clear it."),
                        "template_id": uuid("New template id."),
                        "role_ids": uuid_list("New job role ids."),
                        "pay_lines": pay_lines("Replacement pay lines."),
                        "start_date": date("New proposed start date, YYYY-MM-DD."),
                        "expires_on": date("New expiry date, YYYY-MM-DD."),
                        "custom_clauses": text("New extra clauses, or null to clear them."),
                    }),
                    &["id"],
                )
            },
            call: Route::Patch("/offers/{id}"),
        },
        ToolDef {
            name: "send_offer",
            description: "Send a draft offer to the candidate. An agent's send waits for a person to approve it; the result is a pending action.",
            schema: || {
                object(
                    json!({ "id": uuid("Id of the draft offer to send.") }),
                    &["id"],
                )
            },
            call: Route::Post("/offers/{id}/send"),
        },
        ToolDef {
            name: "list_onboarding",
            description: "List open onboarding checklists, one per worker who is starting.",
            schema: || object(json!({}), &[]),
            call: Route::Get("/onboarding"),
        },
        ToolDef {
            name: "get_onboarding",
            description: "Get a worker's onboarding checklist by worker id. Its id is the checklist_id used by add_onboarding_task.",
            schema: || {
                object(
                    json!({ "worker_id": uuid("Id of the worker.") }),
                    &["worker_id"],
                )
            },
            call: Route::Get("/workers/{worker_id}/onboarding"),
        },
        ToolDef {
            name: "add_onboarding_task",
            description: "Add a task to an onboarding checklist. checklist_id is the checklist's id, from get_onboarding.",
            schema: || {
                object(
                    json!({
                        "checklist_id": uuid("Id of the onboarding checklist."),
                        "title": text("What must be done, up to 200 characters."),
                        "assignee": choice(ASSIGNEE, "worker for the new hire to do, employer for the company to do."),
                        "due_date": date("Date the task is due, YYYY-MM-DD. Optional."),
                        "required": boolean("Whether the task must be done. Defaults to true."),
                    }),
                    &["checklist_id", "title", "assignee"],
                )
            },
            call: Route::Post("/onboarding/{checklist_id}/tasks"),
        },
        ToolDef {
            name: "import_workers_dry_run",
            description: "Check a CSV of workers before import: reports each row as would_create, duplicate or error. Never creates anyone; a person runs the real import in the HRMS.",
            schema: || {
                object(
                    json!({
                        "profile": text("Column profile: `open_hrms`, `patriot_employees`, or a saved profile id."),
                        "csv": text("The CSV text, header row first."),
                        "legal_employer_id": uuid("Legal employer the workers would belong to."),
                        "default_worker_type": choice(WORKER_TYPE, "Worker type for rows that do not give one."),
                        "hire_started": boolean("Treat rows whose start date has passed as hired. Defaults to false."),
                        "allow_duplicates": boolean("Report rows matching an existing worker as importable. Defaults to false."),
                    }),
                    &["profile", "csv", "legal_employer_id", "default_worker_type"],
                )
            },
            call: Route::Post("/imports/workers"),
        },
        ToolDef {
            name: "list_policies",
            description: "List company policies with their draft and published text.",
            schema: || object(json!({}), &[]),
            call: Route::Get("/policies"),
        },
        ToolDef {
            name: "create_policy",
            description: "Create a policy. It starts as a draft and workers cannot see it until it is published.",
            schema: || {
                object(
                    json!({
                        "title": text("Policy title."),
                        "body": text("Policy text."),
                        "worker_types": choice_list(WORKER_TYPE, "Worker types the policy applies to."),
                        "required_at_onboarding": boolean("Whether workers must accept it during onboarding. Defaults to false."),
                        "requires_signature": boolean("Whether workers must sign it with their legal name. Defaults to false."),
                    }),
                    &["title", "body", "worker_types"],
                )
            },
            call: Route::Post("/policies"),
        },
        ToolDef {
            name: "list_documents",
            description: "List document records (metadata only: name, category, dates) for a worker or a category. File content cannot be read through these tools.",
            schema: || {
                object(
                    json!({
                        "worker_id": uuid("Only documents of this worker."),
                        "category": choice(DOCUMENT_CATEGORY, "Only documents in this category."),
                    }),
                    &[],
                )
            },
            call: Route::Get("/documents"),
        },
        ToolDef {
            name: "list_pending_actions",
            description: "List pending actions: changes that a person must approve before they happen, such as sending an offer. Filter by status, for example pending.",
            schema: || {
                object(
                    json!({ "status": choice(PENDING_STATUS, "Only pending actions with this status.") }),
                    &[],
                )
            },
            call: Route::Get("/pending-actions"),
        },
        ToolDef {
            name: "request_personnel_action",
            description: "Request a personnel action for a worker, such as a hire, pay change, role change or termination. reason_code is required. change holds the employment fields the action sets; which fields apply depends on action_type.",
            schema: || {
                object(
                    json!({
                        "worker_id": uuid("Id of the worker the action is for."),
                        "action_type": choice(ACTION_TYPE, "What kind of change this is."),
                        "effective_date": date("Date the change takes effect, YYYY-MM-DD."),
                        "reason_code": text("Short code for why the change is made, for example new_hire or merit."),
                        "notes": text("Free-form notes. Optional."),
                        "change": employment_change(),
                    }),
                    &["worker_id", "action_type", "effective_date", "reason_code"],
                )
            },
            call: Route::Post("/personnel-actions"),
        },
        ToolDef {
            name: "list_personnel_actions",
            description: "List personnel actions, newest effective date first. Filter by worker or by status, for example pending.",
            schema: || {
                object(
                    json!({
                        "worker_id": uuid("Only actions for this worker."),
                        "status": choice(ACTION_STATUS, "Only actions with this status."),
                        "limit": integer("Maximum number of actions to return, 1 to 1000. Defaults to 1000."),
                        "offset": integer("Number of actions to skip, for paging. Defaults to 0."),
                    }),
                    &[],
                )
            },
            call: Route::Get("/personnel-actions"),
        },
        ToolDef {
            name: "approve_personnel_action",
            description: "Approve a personnel action by id. An agent's approval waits for a person to approve it; the result is a pending action.",
            schema: || {
                object(
                    json!({
                        "id": uuid("Id of the personnel action to approve."),
                        "decision_note": text("Optional note for the record."),
                    }),
                    &["id"],
                )
            },
            call: Route::Post("/personnel-actions/{id}/approve"),
        },
        ToolDef {
            name: "list_time_off_types",
            description: "List time-off types, such as vacation or sick leave. Each has an id for requests and balances.",
            schema: || object(json!({}), &[]),
            call: Route::Get("/time-off/types"),
        },
        ToolDef {
            name: "list_holidays",
            description: "List company holidays. Filter by year and, optionally, by legal employer.",
            schema: || {
                object(
                    json!({
                        "year": integer("Year, for example 2026."),
                        "legal_employer_id": uuid("Only holidays of this legal employer."),
                    }),
                    &[],
                )
            },
            call: Route::Get("/holidays"),
        },
        ToolDef {
            name: "get_time_off_balances",
            description: "Get a worker's time-off balance for each type, as of a date (default today).",
            schema: || {
                object(
                    json!({
                        "id": uuid("Id of the worker."),
                        "on": date("Date to check, YYYY-MM-DD. Defaults to today."),
                    }),
                    &["id"],
                )
            },
            call: Route::Get("/workers/{id}/time-off/balances"),
        },
        ToolDef {
            name: "list_time_off_requests",
            description: "List time-off requests. Filter by status, for example pending to see requests waiting for a decision, or by worker.",
            schema: || {
                object(
                    json!({
                        "status": choice(TIME_OFF_STATUS, "Only requests with this status."),
                        "worker_id": uuid("Only requests of this worker."),
                    }),
                    &[],
                )
            },
            call: Route::Get("/time-off/requests"),
        },
        ToolDef {
            name: "create_time_off_request",
            description: "Request time off for a worker. days lists each day with the minutes off that day, dates in ascending order with no repeats. The request waits for approval.",
            schema: || {
                object(
                    json!({
                        "worker_id": uuid("Id of the worker taking the time off."),
                        "type_id": uuid("Id of the time-off type."),
                        "days": {
                            "type": "array",
                            "description": "One entry per day off, 1 to 60 days.",
                            "items": {
                                "type": "object",
                                "properties": {
                                    "date": date("The day off, YYYY-MM-DD."),
                                    "minutes": integer("Minutes off that day, 1 to 1440."),
                                },
                                "required": ["date", "minutes"],
                            },
                        },
                        "note": text("Note for the approver. Optional."),
                    }),
                    &["worker_id", "type_id", "days"],
                )
            },
            call: Route::Post("/time-off/requests"),
        },
        ToolDef {
            name: "approve_time_off_request",
            description: "Approve a pending time-off request by id. It is then recorded in the worker's balance. Approving when the balance is short is refused unless allow_negative is true, which only an owner may set.",
            schema: || {
                object(
                    json!({
                        "id": uuid("Id of the time-off request."),
                        "allow_negative": boolean("Owners only: approve even when the balance is short. Defaults to false."),
                        "note": text("Optional note for the record."),
                    }),
                    &["id"],
                )
            },
            call: Route::Post("/time-off/requests/{id}/approve"),
        },
        ToolDef {
            name: "deny_time_off_request",
            description: "Deny a pending time-off request by id. A note is required so the worker learns why.",
            schema: || {
                object(
                    json!({
                        "id": uuid("Id of the time-off request."),
                        "note": text("Why the request is denied."),
                    }),
                    &["id", "note"],
                )
            },
            call: Route::Post("/time-off/requests/{id}/deny"),
        },
        ToolDef {
            name: "time_off_calendar",
            description: "List time-off requests that overlap a date range, to see who is away. Filter by work location with location_id.",
            schema: || {
                object(
                    json!({
                        "from": date("Start of the range, YYYY-MM-DD, inclusive."),
                        "to": date("End of the range, YYYY-MM-DD, inclusive."),
                        "location_id": uuid("Only requests for this work location."),
                    }),
                    &["from", "to"],
                )
            },
            call: Route::Get("/time-off/calendar"),
        },
        ToolDef {
            name: "list_pay_schedules",
            description: "List pay schedules. Use an id from here with list_pay_periods.",
            schema: || object(json!({}), &[]),
            call: Route::Get("/pay-schedules"),
        },
        ToolDef {
            name: "list_pay_runs",
            description: "List pay runs. Filter by pay period or status, for example draft.",
            schema: || {
                object(
                    json!({
                        "pay_period_id": uuid("Only pay runs for this pay period."),
                        "status": choice(PAY_RUN_STATUS, "Only pay runs with this status."),
                    }),
                    &[],
                )
            },
            call: Route::Get("/pay-runs"),
        },
        ToolDef {
            name: "get_pay_run",
            description: "Get one pay run by id, with every worker's totals: gross pay, worked minutes and warnings.",
            schema: || object(json!({ "id": uuid("Id of the pay run.") }), &["id"]),
            call: Route::Get("/pay-runs/{id}"),
        },
        ToolDef {
            name: "create_pay_run",
            description: "Create a pay run for one pay period. The legal employer comes from the period's pay schedule. Build it with build_pay_run.",
            schema: || {
                object(
                    json!({
                        "pay_period_id": uuid("Id of the pay period to pay."),
                        "notes": text("Free-form notes. Optional."),
                    }),
                    &["pay_period_id"],
                )
            },
            call: Route::Post("/pay-runs"),
        },
        ToolDef {
            name: "build_pay_run",
            description: "Build a pay run's totals from approved timesheets, work logs and pay inputs. Returns the run with every worker's totals.",
            schema: || object(json!({ "id": uuid("Id of the pay run.") }), &["id"]),
            call: Route::Post("/pay-runs/{id}/build"),
        },
        ToolDef {
            name: "list_pay_inputs",
            description: "List pay inputs: bonuses, commission sales, units, reimbursements and adjustments. Filter by worker, date range (inclusive) or status, for example submitted to see inputs waiting for approval.",
            schema: || {
                object(
                    json!({
                        "worker_id": uuid("Only inputs of this worker."),
                        "from": date("Start date, YYYY-MM-DD, inclusive."),
                        "to": date("End date, YYYY-MM-DD, inclusive."),
                        "status": choice(INPUT_STATUS, "Only inputs with this status."),
                    }),
                    &[],
                )
            },
            call: Route::Get("/pay-inputs"),
        },
        ToolDef {
            name: "create_pay_input",
            description: "Record a pay input for a worker: a bonus, commission sale, units, reimbursement or adjustment. Its kind sets which other fields apply. Amounts are in cents.",
            schema: || {
                object(
                    json!({
                        "worker_id": uuid("Id of the worker the input is for."),
                        "date": date("Date the input applies to, YYYY-MM-DD."),
                        "kind": input_kind(),
                        "amount": integer("Amount in cents, for example 5000 for $50.00. Required for bonus, reimbursement and adjustment; must be omitted for commission_sale and units."),
                        "note": text("Free-form note. Required for an adjustment and a discretionary bonus."),
                    }),
                    &["worker_id", "date", "kind"],
                )
            },
            call: Route::Post("/pay-inputs"),
        },
        ToolDef {
            name: "list_contractor_payments",
            description: "List payments made to contractors. Dates are inclusive and compare against the paid date. Filter by worker.",
            schema: || {
                object(
                    json!({
                        "worker_id": uuid("Only payments to this worker."),
                        "from": date("First paid date, YYYY-MM-DD, inclusive."),
                        "to": date("Last paid date, YYYY-MM-DD, inclusive."),
                    }),
                    &[],
                )
            },
            call: Route::Get("/contractor-payments"),
        },
        ToolDef {
            name: "record_contractor_payment",
            description: "Record a payment made to a contractor, with the work logs and events it covers. Amount is in cents. Card payments are never counted for 1099-NEC; other methods count unless reportable_1099 is false.",
            schema: || {
                object(
                    json!({
                        "worker_id": uuid("Id of the contractor paid."),
                        "legal_employer_id": uuid("Id of the legal employer that paid."),
                        "paid_on": date("Date the money moved, YYYY-MM-DD."),
                        "amount": integer("Amount in cents, for example 25000 for $250.00."),
                        "method": choice(PAYMENT_METHOD, "How the money moved."),
                        "reference": text("Check number, transfer id or similar. Optional."),
                        "memo": text("Free-form memo. Optional."),
                        "work_log_ids": uuid_list("Ids of the work logs this payment covers. Optional."),
                        "event_ids": uuid_list("Ids of the events this payment covers. Optional."),
                        "reportable_1099": boolean("Whether the payment counts toward 1099-NEC. Defaults to true."),
                    }),
                    &[
                        "worker_id",
                        "legal_employer_id",
                        "paid_on",
                        "amount",
                        "method",
                    ],
                )
            },
            call: Route::Post("/contractor-payments"),
        },
        ToolDef {
            name: "year_end_summary",
            description: "Summarize a tax year: counts of tax forms by kind and status, and totals by worker.",
            schema: || {
                object(
                    json!({ "year": integer("Tax year, for example 2026.") }),
                    &["year"],
                )
            },
            call: Route::Get("/year-end/{year}/summary"),
        },
        ToolDef {
            name: "list_goals",
            description: "List a worker's goals, with their status and due dates.",
            schema: || object(json!({ "id": uuid("Id of the worker.") }), &["id"]),
            call: Route::Get("/workers/{id}/goals"),
        },
        ToolDef {
            name: "create_goal",
            description: "Set a goal for a worker. It starts active. Returns the new goal.",
            schema: || {
                object(
                    json!({
                        "id": uuid("Id of the worker the goal is for."),
                        "title": text("Goal title."),
                        "description": text("Optional description of the goal."),
                        "due": date("Optional due date, YYYY-MM-DD."),
                    }),
                    &["id", "title"],
                )
            },
            call: Route::Post("/workers/{id}/goals"),
        },
        ToolDef {
            name: "add_goal_check_in",
            description: "Record a progress update on a goal. progress_percent is 0 to 100.",
            schema: || {
                object(
                    json!({
                        "id": uuid("Id of the goal."),
                        "note": text("What progress was made."),
                        "progress_percent": integer("Progress toward the goal, 0 to 100."),
                    }),
                    &["id", "note", "progress_percent"],
                )
            },
            call: Route::Post("/goals/{id}/check-ins"),
        },
        ToolDef {
            name: "list_one_on_ones",
            description: "List a worker's one-on-one meetings, with notes and action items.",
            schema: || object(json!({ "id": uuid("Id of the worker.") }), &["id"]),
            call: Route::Get("/workers/{id}/one-on-ones"),
        },
        ToolDef {
            name: "create_one_on_one",
            description: "Record a one-on-one meeting with a worker: notes, action items and the next meeting date.",
            schema: || {
                object(
                    json!({
                        "id": uuid("Id of the worker the meeting was with."),
                        "held_on": date("Date the meeting was held, YYYY-MM-DD."),
                        "notes": text("Meeting notes."),
                        "shared": boolean("Whether the worker can see the meeting. Defaults to false."),
                        "action_items": {
                            "type": "array",
                            "description": "Items agreed in the meeting.",
                            "items": {
                                "type": "object",
                                "properties": {
                                    "text": text("What must be done."),
                                    "owner": choice(&["worker", "manager"], "Who does it."),
                                    "due": date("Due date, YYYY-MM-DD. Optional."),
                                    "done": boolean("Whether it is done. Defaults to false."),
                                },
                                "required": ["text", "owner"],
                            },
                        },
                        "next_on": date("Date of the next meeting, YYYY-MM-DD. Optional."),
                    }),
                    &["id", "held_on"],
                )
            },
            call: Route::Post("/workers/{id}/one-on-ones"),
        },
        ToolDef {
            name: "add_feedback_note",
            description: "Write a feedback note about a worker. kind praise, coaching or observation applies to employees; contractor_performance applies to contractors. visibility private is seen by the author's management chain and HR; shared is also seen by the worker; hr_only is for HR and owners, and agents cannot read it back.",
            schema: || {
                object(
                    json!({
                        "id": uuid("Id of the worker the note is about."),
                        "kind": choice(NOTE_KIND, "What kind of note this is."),
                        "visibility": choice(NOTE_VISIBILITY, "Who can see the note."),
                        "body": text("The note text."),
                        "shift_id": uuid("Id of the shift the note is about. Optional."),
                        "event_id": uuid("Id of the event the note is about. Optional."),
                    }),
                    &["id", "kind", "visibility", "body"],
                )
            },
            call: Route::Post("/workers/{id}/feedback"),
        },
        ToolDef {
            name: "list_training_items",
            description: "List training items and certifications the organization tracks, with their validity periods and the roles that require them.",
            schema: || object(json!({}), &[]),
            call: Route::Get("/training-items"),
        },
        ToolDef {
            name: "assign_training",
            description: "Ask a worker to complete a training item by a due date. Returns the assignment.",
            schema: || {
                object(
                    json!({
                        "worker_id": uuid("Id of the worker to assign the training to."),
                        "item_id": uuid("Id of the training item."),
                        "due_on": date("Date the training is due, YYYY-MM-DD."),
                    }),
                    &["worker_id", "item_id", "due_on"],
                )
            },
            call: Route::Post("/training-assignments"),
        },
        ToolDef {
            name: "training_standing",
            description: "Get a worker's standing on each required training item: current, expiring soon, expired or missing.",
            schema: || object(json!({ "id": uuid("Id of the worker.") }), &["id"]),
            call: Route::Get("/workers/{id}/training-standing"),
        },
        ToolDef {
            name: "expiring_certifications",
            description: "List completed training and certifications that have expired or expire within a number of days. Defaults to 30 days.",
            schema: || {
                object(
                    json!({
                        "within_days": integer("Look-ahead window in days. Defaults to 30."),
                    }),
                    &[],
                )
            },
            call: Route::Get("/training/expiring"),
        },
        ToolDef {
            name: "start_offboarding",
            description: "Start a worker's offboarding: a checklist of exit tasks, due from the last day. reason is required. Only one open offboarding per worker is allowed.",
            schema: || {
                object(
                    json!({
                        "id": uuid("Id of the worker leaving."),
                        "separation": choice(SEPARATION, "Why the worker is leaving."),
                        "reason": text("Why the worker is leaving, up to 2000 characters."),
                        "notice_date": date("Date notice was given, YYYY-MM-DD. Optional."),
                        "last_day": date("The worker's last day, YYYY-MM-DD."),
                        "rehire_eligible": boolean("Whether the worker may be rehired. Optional."),
                        "personnel_action_id": uuid("Id of an existing termination action to link. Optional."),
                    }),
                    &["id", "separation", "reason", "last_day"],
                )
            },
            call: Route::Post("/workers/{id}/offboarding"),
        },
        ToolDef {
            name: "get_offboarding",
            description: "Get a worker's offboarding records, with their tasks and status.",
            schema: || object(json!({ "id": uuid("Id of the worker.") }), &["id"]),
            call: Route::Get("/workers/{id}/offboarding"),
        },
        ToolDef {
            name: "list_open_offboarding",
            description: "List offboardings that are still open, with their tasks.",
            schema: || object(json!({}), &[]),
            call: Route::Get("/offboarding"),
        },
        ToolDef {
            name: "run_report",
            description: "Run a report and return its table as JSON: columns and rows. hours and labor-cost use from and to (inclusive); group_by applies to hours. Reports: hours, labor-cost, overtime, ytd-earnings, onboarding, headcount.",
            schema: || {
                object(
                    json!({
                        "name": choice(REPORT_NAME, "Which report to run."),
                        "from": date("Start of the range, YYYY-MM-DD, inclusive."),
                        "to": date("End of the range, YYYY-MM-DD, inclusive."),
                        "group_by": choice(REPORT_GROUP_BY, "How hours are grouped. Defaults to worker."),
                    }),
                    &["name"],
                )
            },
            call: Route::Get("/reports/{name}"),
        },
        ToolDef {
            name: "compliance_items",
            description: "List the compliance items as of today, JSON only: open I-9 sections, new-hire reports, E-Verify cases, expiring work authorizations, expiring certifications and documents, unacknowledged policies and open offboarding tasks. Each has a severity, worker and due date.",
            schema: || object(json!({}), &[]),
            call: Route::Get("/compliance"),
        },
        ToolDef {
            name: "list_terms",
            description: "List the UI terms the organization uses for records (for example worker, event, shift, job_role), with the singular and plural names and whether each is customized.",
            schema: || object(json!({}), &[]),
            call: Route::Get("/terms"),
        },
    ]
}

/// Finds a tool by its exact name.
pub fn find(name: &str) -> Option<ToolDef> {
    tools().into_iter().find(|t| t.name == name)
}

fn object(properties: Value, required: &[&str]) -> Value {
    json!({ "type": "object", "properties": properties, "required": required })
}

fn text(description: &str) -> Value {
    json!({ "type": "string", "description": description })
}

fn uuid(description: &str) -> Value {
    json!({ "type": "string", "format": "uuid", "description": description })
}

fn integer(description: &str) -> Value {
    json!({ "type": "integer", "description": description })
}

/// A calendar date, `YYYY-MM-DD`.
fn date(description: &str) -> Value {
    json!({ "type": "string", "format": "date", "description": description })
}

/// An instant with a time zone offset, RFC 3339.
fn datetime(description: &str) -> Value {
    json!({ "type": "string", "format": "date-time", "description": description })
}

fn uuid_list(description: &str) -> Value {
    json!({
        "type": "array",
        "items": { "type": "string", "format": "uuid" },
        "description": description,
    })
}

/// The unpaid or paid breaks of a time entry. An open break has no `end`.
fn breaks(description: &str) -> Value {
    json!({
        "type": "array",
        "description": description,
        "items": {
            "type": "object",
            "properties": {
                "start": datetime("When the break started."),
                "end": datetime("When the break ended. Omit while the break is still running."),
                "paid": boolean("true for a paid break."),
            },
            "required": ["start", "paid"],
        },
    })
}

fn boolean(description: &str) -> Value {
    json!({ "type": "boolean", "description": description })
}

fn choice(values: &[&str], description: &str) -> Value {
    json!({ "type": "string", "enum": values, "description": description })
}

/// An array where each item is one of `values`.
fn choice_list(values: &[&str], description: &str) -> Value {
    json!({
        "type": "array",
        "description": description,
        "items": { "type": "string", "enum": values },
    })
}

/// Pay lines of an agreement, offer or pay check. Fields that do not apply to the basis are omitted.
fn pay_lines(description: &str) -> Value {
    json!({
        "type": "array",
        "description": description,
        "items": {
            "type": "object",
            "properties": {
                "role_id": uuid("Job role this line pays. Omit for the default line for every other role."),
                "basis": choice(AGREEMENT_PAY_BASIS, "How the line is paid."),
                "amount": integer("Amount in cents, for example 2500 for $25.00."),
                "unit_label": text("per_unit only: the unit counted, for example photo."),
                "commission_bps": integer("commission only: rate in basis points, 1000 = 10.00%."),
                "commission_base": choice(COMMISSION_BASE, "commission only: booked or collected money."),
                "draw": integer("commission only: advance against commission, in cents."),
                "overtime_eligible": boolean("Whether overtime applies. Defaults to false."),
                "description": text("Free-form description of the line."),
            },
            "required": ["basis", "amount"],
        },
    })
}

/// The employment fields a personnel action sets. Which ones apply depends on the action type.
fn employment_change() -> Value {
    json!({
        "type": "object",
        "description": "Employment fields the action sets. Only the fields its action_type allows are accepted.",
        "properties": {
            "worker_type": choice(WORKER_TYPE, "New worker type."),
            "status": choice(WORKER_STATUS, "New status, for example active for a hire."),
            "legal_employer_id": uuid("New legal employer id."),
            "home_location_id": uuid("New home location id, or null to clear it."),
            "department_id": uuid("New department id, or null to clear it."),
            "manager_id": uuid("New manager id, or null to clear it."),
            "flsa_status": choice(FLSA_STATUS, "New FLSA status, or null to clear it."),
            "contractor_entity": choice(CONTRACTOR_ENTITY, "New contractor entity, or null to clear it."),
            "business_name": text("New business name, or null to clear it."),
            "start_date": date("New start date, YYYY-MM-DD, or null to clear it."),
            "end_date": date("New end date, YYYY-MM-DD, or null to clear it."),
        },
    })
}

/// A pay input's kind. `type` picks the kind; the other fields apply only to that kind.
fn input_kind() -> Value {
    json!({
        "type": "object",
        "description": "What the input records. type picks the kind; the other fields apply only to that kind. commission_sale: basis, revenue, reference. units: role_id, quantity, unit_label. bonus: discretionary. reimbursement: category. adjustment: no extra fields.",
        "properties": {
            "type": choice(INPUT_KIND, "Which kind of input this is."),
            "basis": choice(COMMISSION_BASE, "commission_sale only: booked or collected."),
            "revenue": integer("commission_sale only: revenue in cents."),
            "reference": text("commission_sale only: invoice or booking id."),
            "role_id": uuid("units only: job role the units pay under. Optional."),
            "quantity": integer("units only: number of units counted."),
            "unit_label": text("units only: the unit counted, for example class."),
            "discretionary": boolean("bonus only: true for a discretionary bonus."),
            "category": text("reimbursement only: mileage, travel, per_diem or other."),
        },
        "required": ["type"],
    })
}

fn address(description: &str) -> Value {
    json!({
        "type": "object",
        "description": description,
        "properties": {
            "line1": text("Street address line 1."),
            "line2": text("Street address line 2, such as a suite number."),
            "city": text("City."),
            "state": text("Two-letter US state code, for example FL."),
            "postal_code": text("ZIP code, 32801 or 32801-1234."),
        },
        "required": ["line1", "city", "state", "postal_code"],
    })
}
