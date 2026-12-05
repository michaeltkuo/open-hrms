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

/// Every v0.1 tool, in the order `tools/list` returns them.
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
            description: "Create a worker record (an employee or a contractor). Employees need flsa_status and must not have contractor_entity. Contractors need contractor_entity and must not have flsa_status. Sensitive data cannot be set through this tool.",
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
                        "status": choice(WORKER_STATUS, "Starting status. Defaults to candidate."),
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
