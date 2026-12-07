/** Mirrors of the Rust types returned by the API. Keep in sync with crates/core. */

export type Uuid = string;

export interface Address {
  line1: string;
  line2?: string | null;
  city: string;
  state: string;
  postal_code: string;
}

export interface LegalEmployer {
  id: Uuid;
  name: string;
  ein: string | null;
  address: Address;
  active: boolean;
  created_at: string;
  updated_at: string;
}

export interface WorkLocation {
  id: Uuid;
  legal_employer_id: Uuid;
  name: string;
  address: Address;
  time_zone: string;
  active: boolean;
  created_at: string;
  updated_at: string;
}

export interface AuditEntry {
  id: Uuid;
  actor_user_id: Uuid;
  actor_type: "user" | "agent" | "system";
  action: string;
  entity_type: string;
  entity_id: Uuid;
  before_json: string | null;
  after_json: string | null;
  at: string;
}

// ---- WP-107: job roles, departments, workers, custom fields (mirrors crates/core) ----

/** Money in integer cents (crates/core/src/money.rs). */
export type Cents = number;

export type PayBasis = "hourly" | "per_event" | "per_shift" | "daily" | "salary" | "project_fee";
export type WorkerEligibility = "employees" | "contractors" | "both";
export type Eeo1Category =
  | "executive_senior_officials"
  | "first_mid_officials"
  | "professionals"
  | "technicians"
  | "sales_workers"
  | "administrative_support"
  | "craft_workers"
  | "operatives"
  | "laborers_helpers"
  | "service_workers";

export interface JobRole {
  id: Uuid;
  organization_id: Uuid;
  name: string;
  description: string | null;
  default_pay_basis: PayBasis;
  default_rate: Cents | null;
  eligibility: WorkerEligibility;
  workers_comp_code: string | null;
  eeo1_category: Eeo1Category | null;
  flsa_exempt_eligible: boolean;
  active: boolean;
  created_at: string;
  updated_at: string;
}

/** POST /job-roles body. Optional fields may be null. */
export interface NewJobRole {
  name: string;
  description?: string | null;
  default_pay_basis: PayBasis;
  default_rate?: Cents | null;
  eligibility: WorkerEligibility;
  workers_comp_code?: string | null;
  eeo1_category?: Eeo1Category | null;
  flsa_exempt_eligible?: boolean;
}

/** PATCH /job-roles/{id} body. Omit to leave unchanged; null clears a nullable field. */
export interface UpdateJobRole {
  name?: string;
  description?: string | null;
  default_pay_basis?: PayBasis;
  default_rate?: Cents | null;
  eligibility?: WorkerEligibility;
  workers_comp_code?: string | null;
  eeo1_category?: Eeo1Category | null;
  flsa_exempt_eligible?: boolean;
  active?: boolean;
}

export interface Department {
  id: Uuid;
  organization_id: Uuid;
  name: string;
  /** 1 to 20 letters, digits, "-" or "_". */
  code: string | null;
  parent_id: Uuid | null;
  active: boolean;
  created_at: string;
  updated_at: string;
}

export interface NewDepartment {
  name: string;
  code?: string | null;
  parent_id?: Uuid | null;
}

export interface UpdateDepartment {
  name?: string;
  code?: string | null;
  parent_id?: Uuid | null;
  active?: boolean;
}

export type WorkerType = "employee" | "contractor";
export type WorkerStatus = "candidate" | "onboarding" | "active" | "inactive" | "terminated";
export type FlsaStatus = "non_exempt" | "exempt";
export type ContractorEntity = "individual" | "business";
export type TinType = "ssn" | "ein";

export interface Worker {
  id: Uuid;
  organization_id: Uuid;
  legal_first_name: string;
  legal_middle_name: string | null;
  legal_last_name: string;
  preferred_name: string | null;
  email: string | null;
  phone: string | null;
  address: Address | null;
  custom_fields: Record<string, unknown>;
  worker_type: WorkerType;
  status: WorkerStatus;
  legal_employer_id: Uuid;
  home_location_id: Uuid | null;
  department_id: Uuid | null;
  manager_id: Uuid | null;
  flsa_status: FlsaStatus | null;
  contractor_entity: ContractorEntity | null;
  business_name: string | null;
  /** "YYYY-MM-DD" */
  start_date: string | null;
  /** "YYYY-MM-DD" */
  end_date: string | null;
  tin_last4: string | null;
  created_at: string;
  updated_at: string;
}

/** POST /workers body. */
export interface NewWorker {
  legal_first_name: string;
  legal_middle_name?: string | null;
  legal_last_name: string;
  preferred_name?: string | null;
  email?: string | null;
  phone?: string | null;
  address?: Address | null;
  custom_fields?: Record<string, unknown>;
  worker_type: WorkerType;
  legal_employer_id: Uuid;
  home_location_id?: Uuid | null;
  department_id?: Uuid | null;
  manager_id?: Uuid | null;
  flsa_status?: FlsaStatus | null;
  contractor_entity?: ContractorEntity | null;
  business_name?: string | null;
  start_date?: string | null;
  end_date?: string | null;
}

/** PATCH /workers/{id} body (identity and contact only; unknown fields are rejected). */
export interface UpdateWorkerProfile {
  legal_first_name?: string;
  legal_middle_name?: string | null;
  legal_last_name?: string;
  preferred_name?: string | null;
  email?: string | null;
  phone?: string | null;
  address?: Address | null;
  custom_fields?: Record<string, unknown>;
}

/** GET and PUT /workers/{id}/sensitive. PUT clears any absent field. */
export interface SensitiveData {
  tin?: string | null;
  tin_type?: TinType | null;
  /** "YYYY-MM-DD" */
  date_of_birth?: string | null;
  bank_routing?: string | null;
  bank_account?: string | null;
}

export type CustomEntity = "worker" | "event" | "shift" | "agreement";
export type FieldType = "text" | "number" | "date" | "select" | "link" | "boolean";

export interface CustomFieldDef {
  id: Uuid;
  organization_id: Uuid;
  entity: CustomEntity;
  key: string;
  label: string;
  field_type: FieldType;
  options: string[];
  required: boolean;
  help_text: string | null;
  position: number;
  active: boolean;
  created_at: string;
  updated_at: string;
}

/** POST /custom-fields body. `options` only for select. */
export interface NewCustomFieldDef {
  entity: CustomEntity;
  key: string;
  label: string;
  field_type: FieldType;
  options?: string[] | null;
  required?: boolean;
  help_text?: string | null;
  position?: number | null;
}

/** PATCH /custom-fields/{id} body. `key` and `field_type` cannot be sent. */
export interface UpdateCustomFieldDef {
  label?: string;
  options?: string[];
  required?: boolean;
  help_text?: string | null;
  position?: number;
  active?: boolean;
}

// ---- WP-115: personnel actions, employment change, edit bodies (mirrors crates/core) ----

export type ActionType =
  | "hire"
  | "rehire"
  | "pay_change"
  | "role_change"
  | "promotion"
  | "transfer"
  | "manager_change"
  | "type_change"
  | "leave_start"
  | "leave_return"
  | "termination"
  | "profile_change";

export type ActionStatus = "pending" | "approved" | "rejected" | "applied" | "cancelled" | "failed";

/**
 * Employment fields an action may set (crates/core/src/workers.rs `EmploymentChange`).
 * Absent means unchanged; `null` clears a nullable field.
 */
export interface EmploymentChange {
  worker_type?: WorkerType;
  status?: WorkerStatus;
  legal_employer_id?: Uuid;
  home_location_id?: Uuid | null;
  department_id?: Uuid | null;
  manager_id?: Uuid | null;
  flsa_status?: FlsaStatus | null;
  contractor_entity?: ContractorEntity | null;
  business_name?: string | null;
  /** "YYYY-MM-DD" */
  start_date?: string | null;
  /** "YYYY-MM-DD" */
  end_date?: string | null;
}

/** The names of `EmploymentChange` fields. */
export type ChangeField = keyof EmploymentChange;

/** A dated, approved employment change (GET /personnel-actions, GET /workers/{id}/history). */
export interface PersonnelAction {
  id: Uuid;
  organization_id: Uuid;
  worker_id: Uuid;
  action_type: ActionType;
  /** "YYYY-MM-DD" */
  effective_date: string;
  reason_code: string;
  notes: string | null;
  change: EmploymentChange;
  status: ActionStatus;
  requested_by: Uuid;
  approved_by: Uuid | null;
  decided_at: string | null;
  applied_at: string | null;
  decision_note: string | null;
  created_at: string;
  updated_at: string;
}

/** POST /personnel-actions body. */
export interface NewPersonnelAction {
  worker_id: Uuid;
  action_type: ActionType;
  /** "YYYY-MM-DD" */
  effective_date: string;
  reason_code: string;
  notes?: string | null;
  change: EmploymentChange;
}

/** Body for POST /personnel-actions/{id}/reject (note required); approve takes an optional note. */
export interface DecisionInput {
  decision_note?: string | null;
}

/** PATCH /legal-employers/{id} body. Omit to leave unchanged; null clears `ein`. */
export interface UpdateLegalEmployer {
  name?: string;
  ein?: string | null;
  address?: Address;
  active?: boolean;
}

/** PATCH /work-locations/{id} body. */
export interface UpdateWorkLocation {
  name?: string;
  address?: Address;
  time_zone?: string;
  active?: boolean;
}

// WP-311: scheduling admin. Mirrors crates/core/src/{scheduling,shift_board,conflicts}.rs.

/** Access roles as the API serializes them (GET /me `roles`). */
export type AccessRole =
  | "owner"
  | "hr_admin"
  | "payroll_admin"
  | "manager"
  | "employee"
  | "contractor"
  | "accountant"
  | "investigator";

/** GET /me. The signed-in user; `roles` decides which schedule actions are shown. */
export interface AccountUser {
  id: Uuid;
  email: string;
  display_name: string;
  worker_id: Uuid | null;
  roles: AccessRole[];
  active: boolean;
  created_at: string;
}

export type EventStatus = "draft" | "confirmed" | "cancelled";
export type FillMethod = "assign" | "claim" | "request";
export type ShiftStatus = "draft" | "published" | "cancelled";
export type AssignmentStatus = "assigned" | "offered" | "declined" | "dropped" | "removed";

/** A dated block of work, such as a festival. Dates are "YYYY-MM-DD". */
export interface Event {
  id: Uuid;
  organization_id: Uuid;
  name: string;
  location_id: Uuid | null;
  starts_on: string;
  ends_on: string;
  notes: string | null;
  custom_fields: Record<string, unknown>;
  status: EventStatus;
  created_at: string;
  updated_at: string;
}

/** POST /events body. */
export interface NewEvent {
  name: string;
  location_id?: Uuid | null;
  starts_on: string;
  ends_on: string;
  notes?: string | null;
  custom_fields?: Record<string, unknown>;
}

/** PATCH /events/{id} body. Omit to leave unchanged; null clears `location_id` or `notes`. */
export interface UpdateEvent {
  name?: string;
  location_id?: Uuid | null;
  starts_on?: string;
  ends_on?: string;
  notes?: string | null;
  custom_fields?: Record<string, unknown>;
  status?: "draft" | "confirmed";
}

/** One pay line. Fields that do not apply to the basis must be absent. Amounts are cents. */
export interface PayLineInput {
  role_id?: Uuid | null;
  basis: PayBasis;
  amount: Cents;
  unit_label?: string | null;
  commission_bps?: number | null;
  commission_base?: "booked" | "collected" | null;
  draw?: Cents | null;
  overtime_eligible?: boolean;
  description?: string | null;
}

/** A slot of work at one location for one role. Times are RFC 3339 instants. */
export interface Shift {
  id: Uuid;
  organization_id: Uuid;
  event_id: Uuid | null;
  location_id: Uuid;
  role_id: Uuid;
  starts_at: string;
  ends_at: string;
  unpaid_break_minutes: number;
  headcount: number;
  fill_method: FillMethod;
  pay_override: PayLineInput | null;
  notes: string | null;
  status: ShiftStatus;
  published_at: string | null;
  created_at: string;
  updated_at: string;
}

/** POST /shifts body. Defaults when omitted: 0 break minutes, headcount 1, fill method `assign`. */
export interface NewShift {
  event_id?: Uuid | null;
  location_id: Uuid;
  role_id: Uuid;
  starts_at: string;
  ends_at: string;
  unpaid_break_minutes?: number;
  headcount?: number;
  fill_method?: FillMethod;
  pay_override?: PayLineInput | null;
  notes?: string | null;
}

/** One worker's place on one shift. */
export interface Assignment {
  id: Uuid;
  organization_id: Uuid;
  shift_id: Uuid;
  worker_id: Uuid;
  status: AssignmentStatus;
  assigned_by: Uuid;
  created_at: string;
  updated_at: string;
}

/** A shift from GET /shifts and GET /shifts/{id}, with its assigned workers and open slots. */
export interface ShiftView extends Shift {
  /** Assignments with status `assigned` only. */
  assigned: Assignment[];
  open_slots: number;
}

export type ConflictKind =
  | "double_booked"
  | "too_little_rest"
  | "projected_overtime"
  | "time_off"
  | "minor_hours"
  | "minor_time_of_day"
  | "minor_school_day";

/** `block` stops an assignment; `warn` is shown to the manager only. */
export type ConflictSeverity = "block" | "warn";

export interface ConflictWarning {
  kind: ConflictKind;
  severity: ConflictSeverity;
  message: string;
}

/** POST /shifts/{id}/assign response: the assignment fields plus `warnings`. */
export type AssignResult = Assignment & { warnings: ConflictWarning[] };

export type RequestStatus = "pending" | "approved" | "declined" | "withdrawn";
export type SwapStatus = "proposed" | "accepted" | "completed" | "cancelled";

/** A worker's request for a slot on a `request`-fill shift. */
export interface ShiftRequest {
  id: Uuid;
  organization_id: Uuid;
  shift_id: Uuid;
  worker_id: Uuid;
  status: RequestStatus;
  decided_by: Uuid | null;
  decided_at: string | null;
  created_at: string;
  updated_at: string;
}

/** A swap of two workers' shifts. */
export interface ShiftSwap {
  id: Uuid;
  organization_id: Uuid;
  requester_shift_id: Uuid;
  requester_worker_id: Uuid;
  target_shift_id: Uuid;
  target_worker_id: Uuid;
  status: SwapStatus;
  decided_by: Uuid | null;
  completed_at: string | null;
  created_at: string;
  updated_at: string;
}

/** POST /shifts/{id}/offer body. Returns one `offered` assignment per worker. */
export interface OfferInput {
  worker_ids: Uuid[];
}
