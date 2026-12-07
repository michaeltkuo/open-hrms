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

// ---- WP-312: time entries, timesheets, work logs, pay schedules, webhooks (mirrors crates/core) ----

/** Minutes are integers (crates/core/src/time.rs `Minutes`, serialized as a plain number). */
export type Minutes = number;

export type AccessRole =
  | "owner"
  | "hr_admin"
  | "payroll_admin"
  | "manager"
  | "employee"
  | "contractor"
  | "accountant"
  | "investigator";

/** The signed-in user from `GET /me` (crates/store/src/users.rs `User`). Used to hide actions the API forbids. */
export interface CurrentUser {
  id: Uuid;
  organization_id: Uuid;
  email: string;
  display_name: string;
  worker_id: Uuid | null;
  roles: AccessRole[];
  active: boolean;
  created_at: string;
}

/** A paid or unpaid break inside a time entry. `end` is null while the break is open. */
export interface Break {
  start: string;
  end: string | null;
  paid: boolean;
}

export type EntrySource = "clock" | "manual" | "import";

export type TimeException = "missed_punch" | "overlap" | "long_shift" | "far_from_schedule" | "unscheduled";

export interface TimeEntry {
  id: Uuid;
  organization_id: Uuid;
  worker_id: Uuid;
  role_id: Uuid;
  location_id: Uuid | null;
  shift_id: Uuid | null;
  clock_in: string;
  clock_out: string | null;
  breaks: Break[];
  source: EntrySource;
  notes: string | null;
  /** "YYYY-MM-DD" */
  work_date: string;
  locked: boolean;
  voided: boolean;
  created_by: Uuid;
  created_at: string;
  updated_at: string;
}

/** A time entry with computed minutes and exception flags (`GET /time-entries`, `GET /time-entries/{id}`). */
export interface EntryView {
  entry: TimeEntry;
  worked_minutes: Minutes | null;
  exceptions: TimeException[];
}

/** One change to a time entry (`GET /time-entries/{id}/history`). */
export interface EntryRevision {
  id: Uuid;
  entry_id: Uuid;
  changed_by: Uuid;
  reason: string;
  before: TimeEntry;
  after: TimeEntry;
  at: string;
}

/** POST /time-entries body (manual entry for a missed punch). */
export interface NewTimeEntry {
  worker_id: Uuid;
  role_id: Uuid;
  location_id?: Uuid | null;
  shift_id?: Uuid | null;
  clock_in: string;
  clock_out: string;
  breaks?: Break[];
  notes?: string | null;
  reason: string;
}

/** PATCH /time-entries/{id} body. Omit a field to leave it unchanged; `reason` is always required. */
export interface UpdateTimeEntryInput {
  clock_in?: string;
  clock_out?: string | null;
  notes?: string | null;
  reason: string;
}

export type TimesheetStatus = "draft" | "submitted" | "approved" | "locked";

export interface TimesheetComment {
  author: Uuid;
  text: string;
  at: string;
}

export interface Timesheet {
  id: Uuid;
  organization_id: Uuid;
  worker_id: Uuid;
  pay_period_id: Uuid;
  status: TimesheetStatus;
  submitted_at: string | null;
  approved_by: Uuid | null;
  approved_at: string | null;
  locked_at: string | null;
  comments: TimesheetComment[];
  created_at: string;
  updated_at: string;
}

/** A pair serialized as a JSON array: [ "YYYY-MM-DD", minutes ]. */
export type DateMinutes = [string, Minutes];

/** `GET /workers/{id}/timesheets/{period_id}`: the timesheet, its period, entries and summary. */
export interface TimesheetView {
  timesheet: Timesheet;
  period: PayPeriod;
  entries: EntryView[];
  days: DateMinutes[];
  total: Minutes;
  /** Keyed by the Sunday that starts each workweek. */
  weeks: DateMinutes[];
  exceptions: number;
}

/** One id's outcome from `POST /timesheets/bulk-approve`. */
export interface BulkResult {
  id: Uuid;
  ok: boolean;
  error: string | null;
}

export type WorkLogStatus = "submitted" | "approved" | "rejected" | "paid";

export interface WorkLog {
  id: Uuid;
  organization_id: Uuid;
  worker_id: Uuid;
  /** "YYYY-MM-DD" */
  work_date: string;
  role_id: Uuid | null;
  shift_id: Uuid | null;
  event_id: Uuid | null;
  description: string;
  quantity: number | null;
  minutes: Minutes | null;
  amount: Cents | null;
  status: WorkLogStatus;
  submitted_by: Uuid;
  decided_by: Uuid | null;
  decided_at: string | null;
  decision_note: string | null;
  payment_id: Uuid | null;
  created_at: string;
  updated_at: string;
}

/** Body for `POST /work-logs/{id}/approve` and `/reject`. `note` is required when rejecting. */
export interface WorkLogDecisionInput {
  note?: string | null;
}

export type Frequency = "weekly" | "biweekly" | "semi_monthly" | "monthly";

export type PeriodStatus = "open" | "closed";

export interface PaySchedule {
  id: Uuid;
  organization_id: Uuid;
  legal_employer_id: Uuid;
  name: string;
  frequency: Frequency;
  /** "YYYY-MM-DD" */
  anchor_start: string;
  /** Pay date = period end + this many days (0..=31). */
  pay_day_offset_days: number;
  active: boolean;
  created_at: string;
  updated_at: string;
}

/** POST /pay-schedules body. */
export interface NewPaySchedule {
  legal_employer_id: Uuid;
  name: string;
  frequency: Frequency;
  anchor_start: string;
  pay_day_offset_days: number;
}

/** PATCH /pay-schedules/{id} body. Omit to leave unchanged. */
export interface UpdatePaySchedule {
  name?: string;
  pay_day_offset_days?: number;
  active?: boolean;
}

export interface PayPeriod {
  id: Uuid;
  organization_id: Uuid;
  schedule_id: Uuid;
  /** "YYYY-MM-DD" */
  start_date: string;
  /** "YYYY-MM-DD" */
  end_date: string;
  /** "YYYY-MM-DD" */
  pay_date: string;
  status: PeriodStatus;
  created_at: string;
}

export interface WebhookSubscription {
  id: Uuid;
  organization_id: Uuid;
  url: string;
  events: string[];
  active: boolean;
  created_at: string;
  updated_at: string;
}

/** Returned by create and rotate-secret only. `secret` is shown once and never returned again. */
export interface CreatedWebhookSubscription extends WebhookSubscription {
  secret: string;
}

export type DeliveryStatus = "queued" | "delivered" | "failed";

export interface WebhookDelivery {
  id: Uuid;
  subscription_id: Uuid;
  event_id: Uuid;
  event: string;
  status: DeliveryStatus;
  attempts: number;
  /** HTTP status of the last attempt; null when the request never got a response. */
  last_status: number | null;
  last_error: string | null;
  next_attempt_at: string;
  delivered_at: string | null;
  created_at: string;
}
