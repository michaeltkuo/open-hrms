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
