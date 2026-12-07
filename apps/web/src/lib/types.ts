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

// WP-411: time off (mirrors crates/core/src/time_off.rs, time_off_requests.rs, store users.rs `User`)

/** Built-in access roles (crates/core/src/auth.rs AccessRole, snake_case). */
export type AccessRole =
  | "owner"
  | "hr_admin"
  | "payroll_admin"
  | "manager"
  | "employee"
  | "contractor"
  | "accountant"
  | "investigator";

/** GET /me: the signed-in account. Permissions are derived from `roles` in the UI. */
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

/** A kind of time off (GET/POST /time-off/types, PATCH /time-off/types/{id}). */
export interface TimeOffType {
  id: Uuid;
  organization_id: Uuid;
  name: string;
  code: string;
  paid: boolean;
  tracks_balance: boolean;
  active: boolean;
  created_at: string;
  updated_at: string;
}

/** POST /time-off/types body. `paid` and `tracks_balance` default to true. */
export interface NewTimeOffType {
  name: string;
  code: string;
  paid?: boolean;
  tracks_balance?: boolean;
}

/** PATCH /time-off/types/{id} body. Omit to leave unchanged. The code cannot change. */
export interface UpdateTimeOffType {
  name?: string;
  paid?: boolean;
  tracks_balance?: boolean;
  active?: boolean;
}

/** How a policy earns balance. Serialized with `method` as the tag (crates/core/src/time_off.rs AccrualMethod). */
export type AccrualMethod =
  | { method: "per_hour_worked"; minutes_per_hour_worked: number }
  | { method: "per_pay_period"; minutes: number }
  | { method: "annual_grant"; minutes: number; grant_month: number; grant_day: number }
  | { method: "none" };

/** A rule that gives workers of some types and locations a balance of one type. */
export interface TimeOffPolicy {
  id: Uuid;
  organization_id: Uuid;
  type_id: Uuid;
  name: string;
  worker_types: WorkerType[];
  /** Empty means every work location. */
  location_ids: Uuid[];
  accrual: AccrualMethod;
  cap_minutes: number | null;
  carryover_minutes: number | null;
  waiting_days: number;
  active: boolean;
  created_at: string;
  updated_at: string;
}

/** POST /time-off/policies body. */
export interface NewTimeOffPolicy {
  type_id: Uuid;
  name: string;
  worker_types: WorkerType[];
  location_ids?: Uuid[];
  accrual: AccrualMethod;
  cap_minutes?: number | null;
  carryover_minutes?: number | null;
  waiting_days?: number;
}

/** PATCH /time-off/policies/{id} body. Omit to leave unchanged; null clears `cap_minutes` or `carryover_minutes`. */
export interface UpdateTimeOffPolicy {
  name?: string;
  worker_types?: WorkerType[];
  location_ids?: Uuid[];
  accrual?: AccrualMethod;
  cap_minutes?: number | null;
  carryover_minutes?: number | null;
  waiting_days?: number;
  active?: boolean;
}

/** A company holiday. `legal_employer_id` null means it applies to every employer. */
export interface Holiday {
  id: Uuid;
  organization_id: Uuid;
  legal_employer_id: Uuid | null;
  /** "YYYY-MM-DD" */
  date: string;
  name: string;
  paid: boolean;
}

/** POST /holidays body. */
export interface NewHoliday {
  legal_employer_id?: Uuid | null;
  /** "YYYY-MM-DD" */
  date: string;
  name: string;
  paid?: boolean;
}

/** POST /holidays/federal body. Returns the holidays added; dates already present are skipped. */
export interface InstallFederalHolidays {
  year: number;
  legal_employer_id?: Uuid | null;
}

export type LedgerKind = "accrual" | "grant" | "used" | "adjustment" | "carryover" | "expired";

/** One line of a worker's balance ledger. Positive minutes add to the balance. */
export interface LedgerEntry {
  id: Uuid;
  organization_id: Uuid;
  worker_id: Uuid;
  type_id: Uuid;
  /** "YYYY-MM-DD" */
  date: string;
  minutes: number;
  kind: LedgerKind;
  reference: string | null;
  note: string | null;
  created_by: Uuid;
  created_at: string;
}

/** POST /workers/{id}/time-off/adjust body. `minutes` is non-zero; `note` is required. */
export interface AdjustBalance {
  type_id: Uuid;
  minutes: number;
  note: string;
}

/** One row of GET /workers/{id}/time-off/balances. The API key for the type is `type`. */
export interface TypeBalance {
  type: TimeOffType;
  balance_minutes: number;
}

export type RequestStatus = "pending" | "approved" | "denied" | "cancelled";

/** Minutes charged on one date. */
export interface DayPart {
  /** "YYYY-MM-DD" */
  date: string;
  minutes: number;
}

/** A time-off request (GET /time-off/requests, GET /time-off/calendar). */
export interface TimeOffRequest {
  id: Uuid;
  organization_id: Uuid;
  worker_id: Uuid;
  type_id: Uuid;
  days: DayPart[];
  /** "YYYY-MM-DD" */
  start_date: string;
  /** "YYYY-MM-DD" */
  end_date: string;
  total_minutes: number;
  note: string | null;
  status: RequestStatus;
  decided_by: Uuid | null;
  decided_at: string | null;
  decision_note: string | null;
  created_at: string;
  updated_at: string;
}

/** POST /time-off/requests/{id}/approve body. Only the owner may set `allow_negative`. */
export interface ApproveTimeOffRequest {
  allow_negative?: boolean;
  note?: string;
}

/** POST /time-off/requests/{id}/deny body. The note is required. */
export interface DenyTimeOffRequest {
  note: string;
}

// ---- WP-313: worker portal (shifts, shift board, clock, timesheet, work logs). Mirrors the JSON of
// GET /me, GET /me/shifts, GET /me/board, GET /shift-requests, GET /shift-swaps, GET /me/clock,
// GET /time-entries, GET /me/timesheet, GET /me/work-logs and their action endpoints. ----

/** Whole minutes (crates/core/src/time.rs `Minutes`, serialized as a plain number). */
export type Minutes = number;

/** GET /me: the signed-in user. `worker_id` is null for users with no worker record. */
export interface SessionUser {
  id: Uuid;
  organization_id: Uuid;
  email: string;
  display_name: string;
  worker_id: Uuid | null;
  roles: string[];
  active: boolean;
  created_at: string;
}

/** Pay override on a shift (crates/core/src/agreements.rs `PayLineInput`). */
export interface ShiftPayLineInput {
  role_id: Uuid | null;
  basis: PayBasis | "per_unit" | "commission";
  amount: Cents;
  unit_label: string | null;
  commission_bps: number | null;
  commission_base: "booked" | "collected" | null;
  draw: Cents | null;
  overtime_eligible: boolean;
  description: string | null;
}

export type ShiftFillMethod = "assign" | "claim" | "request";
export type ShiftStatus = "draft" | "published" | "cancelled";

/** A scheduled slot (GET /me/shifts items). Times are RFC 3339 UTC strings. */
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
  fill_method: ShiftFillMethod;
  pay_override: ShiftPayLineInput | null;
  notes: string | null;
  status: ShiftStatus;
  published_at: string | null;
  created_at: string;
  updated_at: string;
}

export type BoardAction = "claim" | "request" | "take";

/** One entry on GET /me/board: a shift plus what this worker can do with it. */
export interface BoardItem extends Shift {
  role_name: string;
  location_name: string;
  /** IANA time zone of the shift's location. */
  location_time_zone: string;
  /** Null when the shift has no event. */
  event_name: string | null;
  action: BoardAction;
  /** Slots open for this worker to take. For a dropped shift, the dropper's slot counts as open. */
  open_slots: number;
  /** Set when `action` is `take`: the drop to pass to POST /shift-drops/{id}/take. */
  drop_id: Uuid | null;
}

export type AssignmentStatus = "assigned" | "offered" | "declined" | "dropped" | "removed";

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

export type ShiftRequestStatus = "pending" | "approved" | "declined" | "withdrawn";

/** A worker's request for a `request`-fill shift (GET /shift-requests). */
export interface ShiftRequest {
  id: Uuid;
  organization_id: Uuid;
  shift_id: Uuid;
  worker_id: Uuid;
  status: ShiftRequestStatus;
  decided_by: Uuid | null;
  decided_at: string | null;
  created_at: string;
  updated_at: string;
}

export type ShiftDropStatus = "open" | "taken" | "cancelled";

/** A worker's offer to give up an assigned shift (returned by POST /shifts/{id}/drop). */
export interface ShiftDrop {
  id: Uuid;
  organization_id: Uuid;
  shift_id: Uuid;
  worker_id: Uuid;
  status: ShiftDropStatus;
  taken_by_worker_id: Uuid | null;
  created_at: string;
  updated_at: string;
}

export type ShiftSwapStatus = "proposed" | "accepted" | "completed" | "cancelled";

/** An exchange of two assigned shifts (GET /shift-swaps). */
export interface ShiftSwap {
  id: Uuid;
  organization_id: Uuid;
  requester_shift_id: Uuid;
  requester_worker_id: Uuid;
  target_shift_id: Uuid;
  target_worker_id: Uuid;
  status: ShiftSwapStatus;
  decided_by: Uuid | null;
  completed_at: string | null;
  created_at: string;
  updated_at: string;
}

/** Body of POST /shift-swaps. */
export interface ShiftSwapInput {
  my_shift_id: Uuid;
  their_shift_id: Uuid;
}

/** A meal or rest break inside a time entry. `end` is null while the break runs. */
export interface TimeClockBreak {
  start: string;
  end: string | null;
  paid: boolean;
}

export type TimeEntrySource = "clock" | "manual" | "import";

export interface TimeEntry {
  id: Uuid;
  organization_id: Uuid;
  worker_id: Uuid;
  role_id: Uuid;
  location_id: Uuid | null;
  shift_id: Uuid | null;
  clock_in: string;
  /** null while the worker is clocked in. */
  clock_out: string | null;
  breaks: TimeClockBreak[];
  source: TimeEntrySource;
  notes: string | null;
  /** Local calendar date of clock-in, "YYYY-MM-DD". */
  work_date: string;
  locked: boolean;
  voided: boolean;
  created_by: Uuid;
  created_at: string;
  updated_at: string;
}

export type TimeEntryException =
  | "missed_punch"
  | "overlap"
  | "long_shift"
  | "far_from_schedule"
  | "unscheduled";

/** A time entry with computed minutes and review flags (GET /time-entries, timesheet entries). */
export interface EntryView {
  entry: TimeEntry;
  /** Worked minutes, or null while the entry is open. */
  worked_minutes: Minutes | null;
  exceptions: TimeEntryException[];
}

export type TimesheetStatus = "draft" | "submitted" | "approved" | "locked";

export interface TimesheetComment {
  /** The user who wrote the note. */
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

export type PeriodStatus = "open" | "closed";

export interface PayPeriod {
  id: Uuid;
  organization_id: Uuid;
  schedule_id: Uuid;
  start_date: string;
  end_date: string;
  pay_date: string;
  status: PeriodStatus;
  created_at: string;
}

/** GET /me/timesheet. `days` and `weeks` are [date, minutes] pairs, in date order. */
export interface TimesheetView {
  timesheet: Timesheet;
  period: PayPeriod;
  entries: EntryView[];
  days: [string, Minutes][];
  total: Minutes;
  weeks: [string, Minutes][];
  exceptions: number;
}

export type WorkLogStatus = "submitted" | "approved" | "rejected" | "paid";

/** A contractor work log (GET /me/work-logs). At least one of quantity, minutes or amount is set. */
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

/** Body of POST /work-logs. */
export interface NewWorkLog {
  worker_id: Uuid;
  work_date: string;
  role_id: Uuid | null;
  shift_id: Uuid | null;
  event_id: Uuid | null;
  description: string;
  quantity: number | null;
  minutes: Minutes | null;
  amount: Cents | null;
}

// WP-311: scheduling admin. Mirrors crates/core/src/{scheduling,shift_board,conflicts}.rs.

/** Access roles as the API serializes them (GET /me `roles`). */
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
  basis: PayBasis | "per_unit" | "commission";
  amount: Cents;
  unit_label?: string | null;
  commission_bps?: number | null;
  commission_base?: "booked" | "collected" | null;
  draw?: Cents | null;
  overtime_eligible?: boolean;
  description?: string | null;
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

export type SwapStatus = "proposed" | "accepted" | "completed" | "cancelled";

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

// ---- WP-312: time entries, timesheets, work logs, pay schedules, webhooks (mirrors crates/core) ----

/** Minutes are integers (crates/core/src/time.rs `Minutes`, serialized as a plain number). */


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

// WP-214: v0.2 admin pages (mirrors crates/api/src/routes/{notifications,pending,auth,accounts,imports,documents,agreements}.rs
// and crates/core/src/{notifications,pending,documents,agreements}.rs, store/src/{users,imports}.rs)

/** One in-app notification (GET /notifications). `link` is a web path to open. */
export interface AppNotification {
  id: Uuid;
  organization_id: Uuid;
  user_id: Uuid;
  kind: string;
  title: string;
  body: string;
  link: string | null;
  read_at: string | null;
  created_at: string;
}

/** GET /notifications/unread-count. */
export interface UnreadCount {
  count: number;
}

/** Lifecycle of a pending agent action (GET /pending-actions?status=). */
export type PendingStatus = "pending" | "approved" | "rejected" | "failed";

/** An operation an agent requested and a person has yet to decide (GET /pending-actions). */
export interface PendingAction {
  id: Uuid;
  organization_id: Uuid;
  kind: string;
  summary: string;
  payload: unknown;
  status: PendingStatus;
  requested_by: Uuid;
  decided_by: Uuid | null;
  decided_at: string | null;
  decision_note: string | null;
  result: unknown;
  created_at: string;
  updated_at: string;
}

/** A login account (GET /users, POST /users). */
export interface UserAccount {
  id: Uuid;
  organization_id: Uuid;
  email: string;
  display_name: string;
  worker_id: Uuid | null;
  roles: AccessRole[];
  active: boolean;
  created_at: string;
}

/** POST /users body. `worker_id` may be null. */
export interface NewUserAccount {
  email: string;
  display_name: string;
  roles: AccessRole[];
  worker_id: Uuid | null;
}

/** Response of POST /users/{id}/invite (201). The link itself is only emailed. */
export interface Invite {
  user_id: Uuid;
  email: string;
  expires_at: string;
}

/** A column mapping for imports (GET /import-profiles). Built-in profiles have a null id; use `name` for them. */
export interface ImportProfile {
  id: Uuid | null;
  builtin: boolean;
  name: string;
  mapping: Record<string, string>;
  date_format: string;
}

/** POST /imports/workers body. `profile` is a built-in name or a saved profile id. */
export interface ImportRequest {
  profile: string;
  csv: string;
  legal_employer_id: Uuid;
  default_worker_type: WorkerType;
  dry_run: boolean;
  hire_started: boolean;
}

/** One problem with one input field in an import row. */
export interface ImportFieldProblem {
  field: string;
  message: string;
}

/** Outcome of one data row. */
export type ImportRowStatus = "created" | "would_create" | "duplicate" | "error";

/** One row of an import report. */
export interface ImportRowResult {
  row: number;
  status: ImportRowStatus;
  worker_id: Uuid | null;
  name: string;
  errors: ImportFieldProblem[];
}

/** Response of POST /imports/workers (200, also for dry runs). */
export interface ImportReport {
  dry_run: boolean;
  created: number;
  errors: number;
  duplicates: number;
  rows: ImportRowResult[];
  note: string | null;
}

/** Document categories (snake_case, crates/core/src/documents.rs). */
export type DocumentCategory =
  | "offer_letter"
  | "contractor_agreement"
  | "tax_form"
  | "i9"
  | "identity"
  | "certificate_of_insurance"
  | "business_license"
  | "policy"
  | "medical"
  | "certification"
  | "other";

/** A stored document's metadata (GET /documents, GET /documents/expiring). Bytes come from /documents/{id}/content. */
export interface WorkerDocument {
  id: Uuid;
  organization_id: Uuid;
  worker_id: Uuid | null;
  category: DocumentCategory;
  title: string;
  filename: string;
  content_type: string;
  size_bytes: number;
  sha256: string;
  confidential: boolean;
  /** "YYYY-MM-DD" */
  expires_on: string | null;
  signature_id: Uuid | null;
  uploaded_by: Uuid;
  archived_at: string | null;
  created_at: string;
}

/** POST /documents body. `content_base64` is the file bytes without a data-URL prefix. */
export interface NewWorkerDocument {
  worker_id: Uuid | null;
  category: DocumentCategory;
  title: string;
  filename: string;
  content_type: string;
  content_base64: string;
  expires_on: string | null;
  confidential: boolean;
}

/** Pay bases for one pay line (crates/core/src/agreements.rs PayBasis). */
export type PayLineBasis =
  | "hourly"
  | "per_event"
  | "per_shift"
  | "daily"
  | "salary"
  | "project_fee"
  | "per_unit"
  | "commission";

/** Which sales the commission rate applies to. */
export type CommissionBase = "booked" | "collected";

/** One pay line in a request body (POST /workers/{id}/agreements). Money is integer cents.
 *  (Shift pay overrides use the looser `PayLineInput` above.) */
export interface AgreementLineInput {
  role_id: Uuid | null;
  basis: PayLineBasis;
  amount: Cents;
  unit_label: string | null;
  commission_bps: number | null;
  commission_base: CommissionBase | null;
  draw: Cents | null;
  overtime_eligible: boolean;
  description: string | null;
}

/** One saved pay line. `position` orders the lines. */
export interface PayLine {
  id: Uuid;
  role_id: Uuid | null;
  basis: PayLineBasis;
  amount: Cents;
  unit_label: string | null;
  commission_bps: number | null;
  commission_base: CommissionBase | null;
  draw: Cents | null;
  overtime_eligible: boolean;
  description: string | null;
  position: number;
}

/** POST /workers/{id}/agreements body. */
export interface NewAgreement {
  /** "YYYY-MM-DD" */
  effective_date: string;
  lines: AgreementLineInput[];
  notes: string | null;
}

/** A compensation agreement version (GET /workers/{id}/agreements, GET /workers/{id}/agreements/current). */
export interface Agreement {
  id: Uuid;
  organization_id: Uuid;
  worker_id: Uuid;
  version: number;
  /** "YYYY-MM-DD" */
  effective_date: string;
  notes: string | null;
  source_offer_id: Uuid | null;
  lines: PayLine[];
  created_by: Uuid;
  created_at: string;
  updated_at: string;
}

/** A non-blocking pay warning. `line` is the 0-based index into the submitted lines. */
export type AgreementWarning =
  | { kind: "below_minimum_wage"; line: number; minimum: Cents }
  | { kind: "needs_overtime_handling"; line: number }
  | { kind: "employee_basis_for_contractor"; line: number };

/** Response of POST /workers/{id}/agreements (201). */
export interface AgreementCreated {
  agreement: Agreement;
  warnings: AgreementWarning[];
}

/* WP-216: worker portal and public pages */

/** GET /public/offers/{token} (crates/core/src/offers.rs PublicOffer). `start_date` and `expires_on` are "YYYY-MM-DD". */
export interface PublicOffer {
  organization_name: string;
  candidate_name: string;
  worker_type: WorkerType;
  start_date: string;
  expires_on: string;
  /** The frozen offer letter as HTML. Show it in a sandboxed iframe. */
  letter_html: string;
  consent_text: string;
}

/** POST /public/offers/{token}/accept response. */
export interface OfferAcceptResult {
  signature_id: Uuid;
  document_id: Uuid;
}

/** Body of an e-signature (crates/core/src/signatures.rs SignInput). */
export interface SignInput {
  typed_name: string;
  consent: boolean;
}

/** GET /public/invites/{token} (crates/core/src/accounts.rs InviteView). `expires_at` is an RFC 3339 timestamp. */
export interface InviteView {
  email: string;
  display_name: string;
  organization_name: string;
  expires_at: string;
}

/** One policy as the signed-in worker sees it (GET /me/policies). `html` is a fragment; show it sandboxed. */
export interface MyPolicy {
  policy_id: Uuid;
  title: string;
  version: number;
  html: string;
  requires_signature: boolean;
  /** RFC 3339 timestamp, or null when not yet acknowledged at this version. */
  acknowledged_at: string | null;
}

/** Body of POST /policies/{id}/acknowledge. `version` must be the policy's current version. */
export interface PolicyAcknowledgeInput {
  version: number;
  typed_name?: string;
  consent: boolean;
}

/** A form field's type (crates/core/src/forms.rs FieldKind). Money is whole cents. */
export type FormFieldKind =
  | { type: "text" }
  | { type: "date" }
  | { type: "choice"; options: string[] }
  | { type: "money" }
  | { type: "integer" }
  | { type: "bool" }
  | { type: "ssn" };

/** One question on an onboarding form. */
export interface FormField {
  key: string;
  label: string;
  kind: FormFieldKind;
  required: boolean;
  help: string;
}

/** An onboarding form definition (GET /forms). `attestation` is the statement the person signs, when there is one. */
export interface FormDef {
  key: string;
  title: string;
  fields: FormField[];
  attestation: string | null;
}

/** What an onboarding task asks for (crates/core/src/onboarding.rs TaskKind). */
export type OnboardingTaskKind = "form" | "upload" | "acknowledgement" | "employer" | "custom";
/** Open until completed or waived. */
export type OnboardingTaskStatus = "open" | "done" | "waived";
/** Checklist state. */
export type OnboardingChecklistStatus = "open" | "complete" | "cancelled";
/** Who does a task (crates/core/src/rules.rs Assignee). */
export type TaskAssignee = "worker" | "employer";

/** One item on a checklist (GET /me/onboarding). */
export interface OnboardingTask {
  id: Uuid;
  organization_id: Uuid;
  checklist_id: Uuid;
  worker_id: Uuid;
  position: number;
  key: string;
  title: string;
  kind: OnboardingTaskKind;
  assignee: TaskAssignee;
  required: boolean;
  /** "YYYY-MM-DD" */
  due_date: string | null;
  form_key: string | null;
  policy_id: Uuid | null;
  document_id: Uuid | null;
  status: OnboardingTaskStatus;
  completed_by: Uuid | null;
  completed_at: string | null;
  note: string | null;
  source: string | null;
}

/** A worker's onboarding checklist (GET /me/onboarding). `tasks` is in position order. */
export interface OnboardingChecklist {
  id: Uuid;
  organization_id: Uuid;
  worker_id: Uuid;
  status: OnboardingChecklistStatus;
  /** "YYYY-MM-DD" */
  start_date: string;
  state: string;
  created_by: Uuid;
  created_at: string;
  completed_at: string | null;
  tasks: OnboardingTask[];
}

/** Body of POST /onboarding-tasks/{id}/complete. Unknown keys are rejected by the API. */
export interface OnboardingCompleteInput {
  answers?: Record<string, unknown>;
  document_id?: Uuid;
  attest?: boolean;
  note?: string;
}

/** Body of PATCH /workers/{id}/sensitive for the portal's Tax ID card. `null` clears a value. */
export interface SensitiveTinPatch {
  tin?: string | null;
  tin_type?: TinType | null;
}

// ---- WP-215: templates, offers, onboarding, policies (mirrors crates/core/src/{templates,offers,onboarding,forms,policies}.rs) ----

/** Kinds of document template (TemplateKind). */
export type TemplateKind = "offer_letter" | "contractor_agreement";

/** A stored template (GET /templates, GET /templates/{id}). */
export interface Template {
  id: Uuid;
  organization_id: Uuid;
  kind: TemplateKind;
  name: string;
  body: string;
  active: boolean;
  created_at: string;
  updated_at: string;
}

/** POST /templates body. */
export interface NewTemplate {
  kind: TemplateKind;
  name: string;
  body: string;
}

/** PATCH /templates/{id} body. Only the fields that change. */
export interface UpdateTemplate {
  name?: string;
  body?: string;
  active?: boolean;
}

/** POST /templates/preview response. */
export interface TemplatePreview {
  html: string;
}

/** Offer lifecycle (OfferStatus). */
export type OfferStatus = "draft" | "sent" | "accepted" | "declined" | "expired" | "void";

/** A stored offer (GET /offers, GET /offers/{id}). Never includes the letter HTML. */
export interface Offer {
  id: Uuid;
  organization_id: Uuid;
  /** The worker created on acceptance. */
  worker_id: Uuid | null;
  candidate_first_name: string;
  candidate_last_name: string;
  candidate_email: string;
  worker_type: WorkerType;
  flsa_status: FlsaStatus | null;
  contractor_entity: ContractorEntity | null;
  business_name: string | null;
  legal_employer_id: Uuid;
  home_location_id: Uuid | null;
  department_id: Uuid | null;
  manager_id: Uuid | null;
  template_id: Uuid;
  role_ids: Uuid[];
  /** Same shape as a compensation agreement line. */
  pay_lines: AgreementLineInput[];
  /** "YYYY-MM-DD" */
  start_date: string;
  /** "YYYY-MM-DD" */
  expires_on: string;
  custom_clauses: string | null;
  status: OfferStatus;
  sent_at: string | null;
  responded_at: string | null;
  signature_id: Uuid | null;
  document_id: Uuid | null;
  decline_reason: string | null;
  /** SHA-256 (hex) of the frozen letter, set when the offer is sent. */
  letter_sha256: string | null;
  created_by: Uuid;
  created_at: string;
  updated_at: string;
}

/** POST /offers body. */
export interface NewOffer {
  candidate_first_name: string;
  candidate_last_name: string;
  candidate_email: string;
  worker_type: WorkerType;
  flsa_status?: FlsaStatus | null;
  contractor_entity?: ContractorEntity | null;
  business_name?: string | null;
  legal_employer_id: Uuid;
  home_location_id?: Uuid | null;
  department_id?: Uuid | null;
  manager_id?: Uuid | null;
  template_id: Uuid;
  role_ids?: Uuid[];
  pay_lines?: AgreementLineInput[];
  /** "YYYY-MM-DD" */
  start_date: string;
  /** "YYYY-MM-DD" */
  expires_on: string;
  custom_clauses?: string | null;
}

/** PATCH /offers/{id} body. Only the fields that change; null clears a nullable field. */
export interface UpdateOffer {
  candidate_first_name?: string;
  candidate_last_name?: string;
  candidate_email?: string;
  worker_type?: WorkerType;
  flsa_status?: FlsaStatus | null;
  contractor_entity?: ContractorEntity | null;
  business_name?: string | null;
  legal_employer_id?: Uuid;
  home_location_id?: Uuid | null;
  department_id?: Uuid | null;
  manager_id?: Uuid | null;
  template_id?: Uuid;
  role_ids?: Uuid[];
  pay_lines?: AgreementLineInput[];
  start_date?: string;
  expires_on?: string;
  custom_clauses?: string | null;
}

/** Checklist state (ChecklistStatus). */

/** What an onboarding task asks for (TaskKind). */

/** Open until completed or waived (TaskStatus). */

/** Who completes a task (Assignee). */
export type OnboardingAssignee = "worker" | "employer";

/** One checklist task (inside GET /workers/{id}/onboarding). */
export interface OnboardingTask {
  id: Uuid;
  organization_id: Uuid;
  checklist_id: Uuid;
  worker_id: Uuid;
  position: number;
  /** Stable key: the requirement key (e.g. "w4"), "policy:<id>" or "custom:<id>". */
  key: string;
  title: string;
  kind: OnboardingTaskKind;
  assignee: OnboardingAssignee;
  required: boolean;
  /** "YYYY-MM-DD" */
  due_date: string | null;
  /** The form to fill in, when the task has one. */
  form_key: string | null;
  policy_id: Uuid | null;
  document_id: Uuid | null;
  status: OnboardingTaskStatus;
  completed_by: Uuid | null;
  completed_at: string | null;
  note: string | null;
  /** Where the rule comes from (a statute, form or document reference). */
  source: string | null;
  created_at: string;
  updated_at: string;
}

/** A worker's onboarding checklist (GET /workers/{id}/onboarding, GET /me/onboarding). */
export interface OnboardingChecklist {
  id: Uuid;
  organization_id: Uuid;
  worker_id: Uuid;
  status: OnboardingChecklistStatus;
  /** "YYYY-MM-DD" */
  start_date: string;
  /** Two-letter state the rules were chosen for. */
  state: string;
  created_by: Uuid;
  created_at: string;
  completed_at: string | null;
  /** In position order. */
  tasks: OnboardingTask[];
}

/** One row of GET /onboarding. */
export interface OnboardingChecklistSummary {
  checklist_id: Uuid;
  worker_id: Uuid;
  worker_name: string;
  /** "YYYY-MM-DD" */
  start_date: string;
  status: OnboardingChecklistStatus;
  /** Tasks that are done or waived. */
  done: number;
  total: number;
  /** Open required tasks whose due date has passed. */
  overdue: number;
}

/** POST /workers/{id}/onboarding body. */
export interface NewOnboardingChecklist {
  /** "YYYY-MM-DD" */
  start_date: string;
}

/** POST /onboarding/{checklist_id}/tasks body. */
export interface NewOnboardingTask {
  title: string;
  assignee: OnboardingAssignee;
  /** "YYYY-MM-DD" */
  due_date?: string | null;
  required?: boolean;
}

/** POST /onboarding-tasks/{id}/complete body. */
export interface CompleteOnboardingTask {
  answers?: Record<string, unknown> | null;
  document_id?: Uuid | null;
  attest?: boolean | null;
  note?: string | null;
}

/** Field types a form may ask for (FieldKind). Money is whole cents. */
export type OnboardingFieldKind =
  | { type: "text" }
  | { type: "date" }
  | { type: "choice"; options: string[] }
  | { type: "money" }
  | { type: "integer" }
  | { type: "bool" }
  | { type: "ssn" };

/** One question on a form definition (GET /forms). */
export interface OnboardingFormField {
  /** Key in the answers object. Stable. */
  key: string;
  label: string;
  kind: OnboardingFieldKind;
  required: boolean;
  help: string;
}

/** A form definition (GET /forms). `attestation` is the text the person signs, when the form has one. */
export interface OnboardingFormDef {
  key: string;
  title: string;
  fields: OnboardingFormField[];
  attestation: string | null;
}

/** Policy lifecycle (PolicyStatus). */
export type PolicyStatus = "draft" | "published" | "archived";

/** A policy (GET /policies, GET /policies/{id}). */
export interface Policy {
  id: Uuid;
  organization_id: Uuid;
  title: string;
  body: string;
  /** 0 until the first publish, then incremented by each publish. */
  version: number;
  status: PolicyStatus;
  worker_types: WorkerType[];
  required_at_onboarding: boolean;
  requires_signature: boolean;
  published_at: string | null;
  created_by: Uuid;
  created_at: string;
  updated_at: string;
}

/** POST /policies body. */
export interface NewPolicy {
  title: string;
  body: string;
  worker_types: WorkerType[];
  required_at_onboarding?: boolean;
  requires_signature?: boolean;
}

/** PATCH /policies/{id} body. Only the fields that change. */
export interface UpdatePolicy {
  title?: string;
  body?: string;
  worker_types?: WorkerType[];
  required_at_onboarding?: boolean;
  requires_signature?: boolean;
}

/** One applicable worker's acknowledgement of the current policy version (GET /policies/{id}/acknowledgements). */
export interface PolicyAcknowledgementStatus {
  worker_id: Uuid;
  /** "First Last" */
  name: string;
  /** null when the worker has not acknowledged the current version. */
  acknowledged_at: string | null;
}

/** POST /agreements/check body (crates/core/src/agreements.rs AgreementCheckInput). */
export interface AgreementCheckInput {
  worker_type: WorkerType;
  flsa_status: FlsaStatus | null;
  /** Two-letter state where the work happens. */
  state: string;
  /** "YYYY-MM-DD" */
  date: string;
  lines: AgreementLineInput[];
}

/** POST /agreements/check response. `errors` are field problems; `warnings` never block saving. */
export interface AgreementCheckResult {
  errors: { field: string; message: string }[];
  warnings: AgreementWarning[];
}

// WP-511: people management (feedback, corrective actions, HR cases, training, offboarding).
// Shapes mirror the Rust structs in crates/core/src/{feedback,corrective,cases,training,offboarding}.rs.
// Dates are "YYYY-MM-DD" strings; timestamps are RFC 3339 strings.

/** Feedback note kinds (crates/core/src/feedback.rs NoteKind). */
export type FeedbackNoteKind = "praise" | "coaching" | "observation" | "contractor_performance";
/** Feedback note visibility (crates/core/src/feedback.rs Visibility). */
export type FeedbackVisibility = "private" | "shared" | "hr_only";

/** A feedback note about a worker (GET /workers/{id}/feedback). */
export interface FeedbackNote {
  id: Uuid;
  organization_id: Uuid;
  worker_id: Uuid;
  author_user_id: Uuid;
  kind: FeedbackNoteKind;
  visibility: FeedbackVisibility;
  body: string;
  shift_id: Uuid | null;
  event_id: Uuid | null;
  created_at: string;
  updated_at: string;
}

/** POST /workers/{id}/feedback body. */
export interface NewFeedbackNote {
  kind: FeedbackNoteKind;
  visibility: FeedbackVisibility;
  body: string;
}

/** One action item on a 1:1. `owner` is "worker" or "manager". */
export interface FeedbackActionItem {
  text: string;
  owner: "worker" | "manager";
  due: string | null;
  done: boolean;
}

/** A one-on-one (GET /workers/{id}/one-on-ones). */
export interface OneOnOne {
  id: Uuid;
  organization_id: Uuid;
  worker_id: Uuid;
  manager_user_id: Uuid;
  held_on: string;
  notes: string;
  shared: boolean;
  action_items: FeedbackActionItem[];
  next_on: string | null;
  created_at: string;
  updated_at: string;
}

/** POST /workers/{id}/one-on-ones body. */
export interface NewOneOnOne {
  held_on: string;
  notes?: string;
  shared?: boolean;
  action_items?: FeedbackActionItem[];
  next_on?: string | null;
}

/** PATCH /one-on-ones/{id} body. */
export interface UpdateOneOnOne {
  notes?: string;
  shared?: boolean;
  action_items?: FeedbackActionItem[];
  next_on?: string | null;
}

/** Goal status (crates/core/src/feedback.rs GoalStatus). */
export type GoalStatus = "active" | "achieved" | "dropped";

/** A goal (GET /workers/{id}/goals). */
export interface Goal {
  id: Uuid;
  organization_id: Uuid;
  worker_id: Uuid;
  title: string;
  description: string | null;
  due: string | null;
  status: GoalStatus;
  created_by: Uuid;
  created_at: string;
  updated_at: string;
}

/** POST /workers/{id}/goals body. */
export interface NewGoal {
  title: string;
  description?: string | null;
  due?: string | null;
}

/** PATCH /goals/{id} body. */
export interface UpdateGoal {
  title?: string;
  description?: string | null;
  due?: string | null;
  status?: GoalStatus;
}

/** A progress check-in on a goal (POST /goals/{id}/check-ins). */
export interface GoalCheckIn {
  id: Uuid;
  goal_id: Uuid;
  author_user_id: Uuid;
  note: string;
  progress_percent: number;
  at: string;
}

/** POST /goals/{id}/check-ins body. `progress_percent` is 0 to 100. */
export interface NewGoalCheckIn {
  note: string;
  progress_percent: number;
}

/** Corrective action level (crates/core/src/corrective.rs CorrectiveLevel). */
export type CorrectiveLevel = "verbal_warning" | "written_warning" | "final_warning" | "pip";
/** Corrective action status (crates/core/src/corrective.rs CorrectiveStatus). */
export type CorrectiveStatus = "draft" | "issued" | "acknowledged" | "closed";
/** Outcome of a PIP (crates/core/src/corrective.rs PipOutcome). */
export type PipOutcome = "successful" | "extended" | "unsuccessful";

/** A corrective action or PIP (GET /workers/{id}/corrective-actions). */
export interface CorrectiveAction {
  id: Uuid;
  organization_id: Uuid;
  worker_id: Uuid;
  level: CorrectiveLevel;
  incident_date: string;
  summary: string;
  details: string;
  expectations: string;
  consequences: string;
  pip_start: string | null;
  pip_end: string | null;
  status: CorrectiveStatus;
  issued_at: string | null;
  issued_by: Uuid | null;
  acknowledged_at: string | null;
  signature_id: Uuid | null;
  worker_comment: string | null;
  outcome: PipOutcome | null;
  closed_at: string | null;
  created_by: Uuid;
  created_at: string;
  updated_at: string;
}

/** POST /workers/{id}/corrective-actions body. `pip_start` and `pip_end` are required only for a PIP. */
export interface NewCorrectiveAction {
  level: CorrectiveLevel;
  incident_date: string;
  summary: string;
  details?: string;
  expectations: string;
  consequences: string;
  pip_start?: string | null;
  pip_end?: string | null;
}

/** HR case type (crates/core/src/cases.rs CaseType). */
export type CaseType = "complaint" | "harassment_discrimination" | "investigation" | "accommodation" | "workplace_injury" | "other";
/** HR case status (crates/core/src/cases.rs CaseStatus). */
export type CaseStatus = "open" | "investigating" | "resolved" | "closed";
/** Role of a party to a case (crates/core/src/cases.rs PartyRole). */
export type CasePartyRole = "reporter" | "subject" | "witness" | "affected";

/** An HR case (GET /cases, GET /cases/{id}). Parties are not part of this response. */
export interface Case {
  id: Uuid;
  organization_id: Uuid;
  number: string;
  case_type: CaseType;
  status: CaseStatus;
  title: string;
  summary: string;
  intake_by: Uuid;
  intake_channel: string;
  opened_on: string;
  assigned_user_ids: Uuid[];
  outcome: string | null;
  closed_on: string | null;
  created_at: string;
  updated_at: string;
}

/** POST /cases body. `intake_channel` is one of hr, manager, self, other. */
export interface NewCase {
  case_type: CaseType;
  title: string;
  summary: string;
  intake_channel: string;
  opened_on?: string | null;
  assigned_user_ids?: Uuid[];
}

/** PATCH /cases/{id} body. `assigned_user_ids` replaces the whole assignee list. */
export interface UpdateCase {
  status?: CaseStatus;
  assigned_user_ids?: Uuid[];
  outcome?: string | null;
}

/** POST /cases/{id}/parties body: a linked worker or a free-text name, plus a role. */
export interface NewCaseParty {
  worker_id?: Uuid | null;
  name?: string | null;
  role: CasePartyRole;
}

/** An entry on a case timeline (GET /cases/{id}/entries). */
export interface CaseEntry {
  id: Uuid;
  case_id: Uuid;
  author_user_id: Uuid;
  kind: string;
  body: string;
  document_id: Uuid | null;
  at: string;
}

/** POST /cases/{id}/entries body. `kind` is note, interview or evidence; evidence needs `document_id`. */
export interface NewCaseEntry {
  kind: string;
  body: string;
  document_id?: Uuid | null;
}

/** Training item kind (crates/core/src/training.rs ItemKind). */
export type TrainingItemKind = "training" | "certification";
/** Training assignment status (crates/core/src/training.rs AssignmentStatus). */
export type TrainingAssignmentStatus = "open" | "done" | "cancelled";
/** Standing of one required item for one worker (crates/core/src/training.rs Standing). */
export type TrainingStanding = "current" | "expiring_soon" | "expired" | "missing";

/** A training or certification item (GET /training-items). `valid_for_days` null means it never expires. */
export interface TrainingItem {
  id: Uuid;
  organization_id: Uuid;
  name: string;
  kind: TrainingItemKind;
  description: string | null;
  valid_for_days: number | null;
  required_for_role_ids: Uuid[];
  active: boolean;
  created_at: string;
  updated_at: string;
}

/** POST /training-items body. */
export interface NewTrainingItem {
  name: string;
  kind: TrainingItemKind;
  description?: string | null;
  valid_for_days?: number | null;
  required_for_role_ids?: Uuid[];
}

// WP-512: reports, compliance dashboard, terminology (crates/api/src/routes/{reports,compliance,terminology}.rs)

/** One cell of a report table: a string, a number, a boolean or null (crates/core/src/reports.rs Table). */
export type ReportCell = string | number | boolean | null;

/** A report result (GET /reports/{name}): column names and rows aligned with them. */
export interface ReportTable {
  columns: string[];
  rows: ReportCell[][];
}

/** Compliance item urgency (crates/core/src/compliance.rs Severity). */
export type ComplianceSeverity = "overdue" | "due_soon" | "info";

/** Compliance item kind (crates/core/src/compliance.rs ItemKind). */
export type ComplianceItemKind =
  | "i9_section1_missing"
  | "i9_section2"
  | "new_hire_report"
  | "everify"
  | "work_authorization_expiring"
  | "certification_expiring"
  | "policy_unacknowledged"
  | "document_expiring"
  | "offboarding_task";

/** One item needing attention (GET /compliance). `link` is relative to the app root. */
export interface ComplianceItem {
  kind: ComplianceItemKind;
  severity: ComplianceSeverity;
  worker_id: Uuid | null;
  worker_name: string | null;
  due_date: string | null;
  title: string;
  link: string;
}

/** Overdue and due-soon totals; info items are not counted. */
export interface ComplianceCounts {
  overdue: number;
  due_soon: number;
}

/** The compliance dashboard (GET /compliance). */
export interface ComplianceReport {
  counts: ComplianceCounts;
  items: ComplianceItem[];
}

/** A term as the UI sees it: the override if set, otherwise the default (GET /terms). */
export interface Term {
  key: string;
  singular: string;
  plural: string;
  custom: boolean;
}

/** Body for PUT /terms/{key}. */
export interface SetTerm {
  singular: string;
  plural: string;
}

/** A role in a starter kit (GET /starter-kits). */
export interface StarterRoleSummary {
  name: string;
  default_pay_basis: PayBasis;
  default_rate: Cents | null;
}

/** A term a starter kit renames (GET /starter-kits). */
export interface StarterTermSummary {
  key: string;
  singular: string;
  plural: string;
}

/** A starter setup (GET /starter-kits). */
export interface StarterKitSummary {
  key: string;
  name: string;
  description: string;
  roles: StarterRoleSummary[];
  departments: string[];
  custom_field_labels: string[];
  terms: StarterTermSummary[];
}

/** Counts returned by POST /starter-kits/{key}/install. */
export interface StarterKitInstall {
  key: string;
  roles_created: number;
  roles_skipped: number;
  departments_created: number;
  departments_skipped: number;
  custom_fields_created: number;
  custom_fields_skipped: number;
  terms_set: number;
}

/** PATCH /training-items/{id} body. Send null to clear `description` or `valid_for_days`. */
export interface UpdateTrainingItem {
  name?: string;
  kind?: TrainingItemKind;
  description?: string | null;
  valid_for_days?: number | null;
  required_for_role_ids?: Uuid[];
  active?: boolean;
}

/** A completion record for a worker (GET /workers/{id}/training-records, GET /training/expiring). */
export interface TrainingRecord {
  id: Uuid;
  organization_id: Uuid;
  worker_id: Uuid;
  item_id: Uuid;
  completed_on: string;
  expires_on: string | null;
  document_id: Uuid | null;
  certificate_number: string | null;
  verified_by: Uuid | null;
  created_at: string;
}

/** POST /workers/{id}/training-records body. */
export interface NewTrainingRecord {
  item_id: Uuid;
  completed_on: string;
  expires_on?: string | null;
  document_id?: Uuid | null;
  certificate_number?: string | null;
}

/** A training assignment to a worker (GET /training-assignments). */
export interface TrainingAssignment {
  id: Uuid;
  organization_id: Uuid;
  worker_id: Uuid;
  item_id: Uuid;
  due_on: string;
  status: TrainingAssignmentStatus;
  assigned_by: Uuid;
  created_at: string;
}

/** POST /training-assignments body. */
export interface NewTrainingAssignment {
  worker_id: Uuid;
  item_id: Uuid;
  due_on: string;
}

/** One required item and the worker's standing on it (GET /workers/{id}/training-standing). */
export interface TrainingItemStanding {
  item_id: Uuid;
  item_name: string;
  standing: TrainingStanding;
}

/** Separation reason (crates/core/src/offboarding.rs Separation). */
export type Separation = "voluntary" | "involuntary" | "end_of_contract" | "retirement" | "death" | "other";
/** Offboarding status (crates/core/src/offboarding.rs OffboardingStatus). */
export type OffboardingStatus = "open" | "complete" | "cancelled";
/** Offboarding task status (crates/core/src/offboarding.rs TaskStatus). */
export type OffboardingTaskStatus = "open" | "done" | "waived";

/** An offboarding case (GET /offboarding). */
export interface Offboarding {
  id: Uuid;
  organization_id: Uuid;
  worker_id: Uuid;
  personnel_action_id: Uuid | null;
  separation: Separation;
  reason: string;
  notice_date: string | null;
  last_day: string;
  rehire_eligible: boolean | null;
  status: OffboardingStatus;
  created_by: Uuid;
  created_at: string;
  completed_at: string | null;
}

/** One checklist task of an offboarding. `assignee` is employer, worker or manager. */
export interface OffboardingTask {
  id: Uuid;
  offboarding_id: Uuid;
  key: string;
  title: string;
  assignee: string;
  due_on: string | null;
  status: OffboardingTaskStatus;
  note: string | null;
  completed_by: Uuid | null;
  completed_at: string | null;
  position: number;
}

/** An offboarding with its tasks (GET /workers/{id}/offboarding, POST /workers/{id}/offboarding). */
export interface OffboardingDetail extends Offboarding {
  tasks: OffboardingTask[];
}

/** POST /workers/{id}/offboarding body. */
export interface NewOffboarding {
  separation: Separation;
  reason?: string | null;
  notice_date?: string | null;
  last_day: string;
  rehire_eligible?: boolean | null;
  personnel_action_id?: Uuid | null;
}

/** A shift as a worker sees it (GET /me/shifts): every Shift field at the top level, plus the names
 * a worker cannot look up elsewhere. `event_name` is null when the shift has no event. */
export interface MyShift extends Shift {
  role_name: string;
  location_name: string;
  /** IANA time zone of the shift's location. */
  location_time_zone: string;
  event_name: string | null;
}

/** One entry on GET /me/offers: a shift offered to this worker, plus the assignment to accept or decline. */
export type MyOffer = MyShift & { assignment_id: Uuid };

/** One entry on GET /me/swap-candidates: a shift another worker holds that this worker could swap with. */
export type SwapCandidate = MyShift & {
  /** The worker holding the shift. */
  worker_id: Uuid;
  /** Preferred name if set, otherwise the legal first name. */
  worker_first_name: string;
};

/** A job role as listed by GET /me/roles (workers cannot read GET /job-roles). */
export interface JobRoleRef {
  id: Uuid;
  name: string;
}

// WP-513: worker portal (my growth, my training, my cases, my offboarding).
// Mirrors the JSON of the GET/POST routes in crates/api/src/routes/{feedback,training,cases,offboarding,corrective}.rs.

/** Feedback visibility (crates/core/src/feedback.rs Visibility). */

/** Feedback note kind (crates/core/src/feedback.rs NoteKind). */

/** A note about a worker; `GET /me/feedback` returns only the ones shared with the worker. */
export interface FeedbackNote {
  id: Uuid;
  organization_id: Uuid;
  worker_id: Uuid;
  author_user_id: Uuid;
  kind: FeedbackNoteKind;
  visibility: FeedbackVisibility;
  body: string;
  shift_id: Uuid | null;
  event_id: Uuid | null;
  created_at: string;
  updated_at: string;
}

/** An agenda or action item inside a one-on-one. */
export interface FeedbackActionItem {
  text: string;
  owner: "worker" | "manager";
  /** "YYYY-MM-DD" */
  due: string | null;
  done: boolean;
}

/** A one-on-one meeting record. */
export interface FeedbackOneOnOne {
  id: Uuid;
  organization_id: Uuid;
  worker_id: Uuid;
  manager_user_id: Uuid;
  /** "YYYY-MM-DD" */
  held_on: string;
  notes: string;
  shared: boolean;
  action_items: FeedbackActionItem[];
  /** "YYYY-MM-DD" */
  next_on: string | null;
  created_at: string;
  updated_at: string;
}

/** Goal lifecycle (crates/core/src/feedback.rs GoalStatus). */
export type FeedbackGoalStatus = "active" | "achieved" | "dropped";

/** A goal set for a worker. */
export interface FeedbackGoal {
  id: Uuid;
  organization_id: Uuid;
  worker_id: Uuid;
  title: string;
  description: string | null;
  /** "YYYY-MM-DD" */
  due: string | null;
  status: FeedbackGoalStatus;
  created_by: Uuid;
  created_at: string;
  updated_at: string;
}

/** A progress entry on a goal, from `GET /goals/{id}/check-ins`. */
export interface FeedbackGoalCheckIn {
  id: Uuid;
  goal_id: Uuid;
  author_user_id: Uuid;
  note: string;
  /** 0..=100 */
  progress_percent: number;
  at: string;
}

/** `GET /me/feedback` response (crates/core/src/feedback.rs MyFeedback). */
export interface FeedbackMine {
  notes: FeedbackNote[];
  one_on_ones: FeedbackOneOnOne[];
  goals: FeedbackGoal[];
}

/** Item kind (crates/core/src/training.rs ItemKind). */

/** Standing on one required item (crates/core/src/training.rs Standing). */

/** Standing of the worker on one item. */
export interface TrainingItemStanding {
  item_id: Uuid;
  item_name: string;
  standing: TrainingStanding;
}

/** A completion of an item by a worker. */
export interface TrainingRecord {
  id: Uuid;
  organization_id: Uuid;
  worker_id: Uuid;
  item_id: Uuid;
  /** "YYYY-MM-DD" */
  completed_on: string;
  /** "YYYY-MM-DD" */
  expires_on: string | null;
  document_id: Uuid | null;
  certificate_number: string | null;
  verified_by: Uuid | null;
  created_at: string;
}

/** Assignment status (crates/core/src/training.rs AssignmentStatus). */

/** A request for the worker to complete an item by a due date. */
export interface TrainingAssignment {
  id: Uuid;
  organization_id: Uuid;
  worker_id: Uuid;
  item_id: Uuid;
  /** "YYYY-MM-DD" */
  due_on: string;
  status: TrainingAssignmentStatus;
  assigned_by: Uuid;
  created_at: string;
}

/** `GET /me/training` response (crates/core/src/training.rs TrainingSummary). */
export interface TrainingSummary {
  standing: TrainingItemStanding[];
  records: TrainingRecord[];
  assignments: TrainingAssignment[];
}

/** Case type (crates/core/src/cases.rs CaseType). */

/** Case status (crates/core/src/cases.rs CaseStatus). */

/** A case as the reporting worker sees it (crates/core/src/cases.rs MyCase). */
export interface MyCase {
  id: Uuid;
  number: string;
  case_type: CaseType;
  status: CaseStatus;
  title: string;
  /** "YYYY-MM-DD" */
  opened_on: string;
  /** "YYYY-MM-DD" */
  closed_on: string | null;
  updated_at: string;
}

/** POST /me/cases body (crates/core/src/cases.rs NewSelfCase). Unknown fields are rejected. */
export interface NewSelfCase {
  case_type: CaseType;
  title: string;
  summary: string;
}

/** Corrective level (crates/core/src/corrective.rs CorrectiveLevel). */

/** Corrective status (crates/core/src/corrective.rs CorrectiveStatus). */

/** Outcome of a closed PIP (crates/core/src/corrective.rs PipOutcome). */

/** A corrective action as the worker sees it (`GET /me/corrective-actions`). */
export interface CorrectiveAction {
  id: Uuid;
  organization_id: Uuid;
  worker_id: Uuid;
  level: CorrectiveLevel;
  /** "YYYY-MM-DD" */
  incident_date: string;
  summary: string;
  details: string;
  expectations: string;
  consequences: string;
  /** "YYYY-MM-DD", set only for a PIP */
  pip_start: string | null;
  /** "YYYY-MM-DD", set only for a PIP */
  pip_end: string | null;
  status: CorrectiveStatus;
  issued_at: string | null;
  issued_by: Uuid | null;
  acknowledged_at: string | null;
  signature_id: Uuid | null;
  worker_comment: string | null;
  outcome: PipOutcome | null;
  closed_at: string | null;
  created_by: Uuid;
  created_at: string;
  updated_at: string;
}

/** POST /corrective-actions/{id}/acknowledge body (crates/core/src/corrective.rs AcknowledgeCorrectiveAction). */
export interface AcknowledgeCorrectiveAction {
  typed_name: string;
  consent: boolean;
  comment?: string;
}

/** Acknowledge response (crates/core/src/corrective.rs AcknowledgedCorrectiveAction). */
export interface AcknowledgedCorrectiveAction {
  action: CorrectiveAction;
  note: string;
}

/** Offboarding status (crates/core/src/offboarding.rs OffboardingStatus). */

/** Offboarding task status (crates/core/src/offboarding.rs TaskStatus). */

/** One offboarding task. */
export interface OffboardingTask {
  id: Uuid;
  offboarding_id: Uuid;
  key: string;
  title: string;
  /** "employer", "worker" or "manager" */
  assignee: string;
  /** "YYYY-MM-DD" */
  due_on: string | null;
  status: OffboardingTaskStatus;
  note: string | null;
  completed_by: Uuid | null;
  completed_at: string | null;
  position: number;
}

/** `GET /me/offboarding` item: the worker's own tasks only (crates/core/src/offboarding.rs WorkerOffboarding). */
export interface WorkerOffboarding {
  id: Uuid;
  /** "YYYY-MM-DD" */
  last_day: string;
  status: OffboardingStatus;
  completed_at: string | null;
  tasks: OffboardingTask[];
}

/** A party to an HR case (GET /cases/{id}/parties). Either a linked worker or a free-text name. */
export interface CaseParty {
  case_id: Uuid;
  worker_id: Uuid | null;
  name: string | null;
  role: CasePartyRole;
}

/** A person who may be assigned to a case (GET /cases/assignees). */
export interface CaseAssignee {
  id: Uuid;
  display_name: string;
  email: string;
}

/** A training item a worker may pick when uploading a certificate (GET /me/training-items). */
export interface MyTrainingItem {
  id: Uuid;
  name: string;
  kind: TrainingItemKind;
}

// WP-413: worker portal for time off and pay (crates/core/src/{time_off_requests,pay_runs,pay_inputs,contractor_payments,year_end}.rs)

/** POST /me/time-off/requests body. The worker is the signed-in account's own worker. */
export interface NewMyTimeOffRequest {
  type_id: Uuid;
  days: DayPart[];
  note?: string | null;
}

/** POST /me/time-off/requests response: the request plus the holiday dates that were not charged. */
export interface CreatedTimeOffRequest extends TimeOffRequest {
  /** "YYYY-MM-DD" dates that were holidays of the legal employer and were dropped from the request. */
  skipped_holidays: string[];
}

/** Where a pay run is in its life (crates/core/src/pay_runs.rs PayRunStatus). */
export type PayRunStatus = "draft" | "review" | "locked" | "exported";

/** What a pay line pays for (crates/core/src/pay_calc.rs EarningType). */
export type EarningType =
  | "regular"
  | "overtime"
  | "per_event"
  | "per_shift"
  | "daily"
  | "salary"
  | "project_fee"
  | "per_unit"
  | "commission"
  | "bonus"
  | "reimbursement"
  | "time_off_paid"
  | "holiday"
  | "adjustment"
  | "minimum_wage_make_up"
  | "retro";

/** One pay line in a locked run (flattened PayLineOut in crates/core/src/pay_runs.rs PayRunLine). */
export interface PayRunLine {
  id: Uuid;
  pay_run_id: Uuid;
  worker_id: Uuid;
  position: number;
  /** Set on retro lines: the earlier pay period they pay for. */
  for_period_id: Uuid | null;
  earning: EarningType;
  role_id: Uuid | null;
  minutes: Minutes | null;
  quantity: number | null;
  /** Cents per hour for hourly lines, cents per unit for per-unit lines. */
  rate: Cents | null;
  amount: Cents;
  explanation: string;
  source_ids: Uuid[];
}

/** One locked run's pay for the signed-in worker (GET /me/pay). Dates are "YYYY-MM-DD". */
export interface MyPayRun {
  pay_run_id: Uuid;
  pay_period_id: Uuid;
  start_date: string;
  end_date: string;
  pay_date: string;
  status: PayRunStatus;
  gross: Cents;
  lines: PayRunLine[];
}

/** How a contractor payment was made (crates/core/src/contractor_payments.rs Method). */
export type ContractorPaymentMethod = "ach" | "check" | "card" | "cash" | "other";

/** A payment to a contractor (GET /me/payments). `paid_on` is "YYYY-MM-DD". */
export interface ContractorPayment {
  id: Uuid;
  organization_id: Uuid;
  worker_id: Uuid;
  legal_employer_id: Uuid;
  paid_on: string;
  amount: Cents;
  method: ContractorPaymentMethod;
  reference: string | null;
  memo: string | null;
  work_log_ids: Uuid[];
  event_ids: Uuid[];
  reportable_1099: boolean;
  voided: boolean;
  void_reason: string | null;
  created_by: Uuid;
  created_at: string;
  updated_at: string;
}

/** The kind of a pay input, tagged by `type` (crates/core/src/pay_inputs.rs InputKind). */
export type PayInputKind =
  | {
      type: "commission_sale";
      basis: CommissionBase;
      revenue: Cents;
      reference: string;
    }
  | {
      type: "units";
      role_id: Uuid | null;
      quantity: number;
      unit_label: string;
    }
  | { type: "bonus"; discretionary: boolean }
  | { type: "reimbursement"; category: string }
  | { type: "adjustment" };

/** Where a pay input is in its life (crates/core/src/pay_inputs.rs InputStatus). */
export type PayInputStatus = "submitted" | "approved" | "rejected" | "included";

/** A pay input as the API returns it (GET /me/pay-inputs, POST /me/pay-inputs). `date` is "YYYY-MM-DD". */
export interface PayInput {
  id: Uuid;
  organization_id: Uuid;
  worker_id: Uuid;
  date: string;
  kind: PayInputKind;
  /** Only bonus, reimbursement and adjustment carry an amount. */
  amount: Cents | null;
  note: string | null;
  status: PayInputStatus;
  pay_run_id: Uuid | null;
  created_by: Uuid;
  decided_by: Uuid | null;
  decided_at: string | null;
  created_at: string;
  updated_at: string;
}

/** POST /me/pay-inputs body. Workers may submit units and reimbursements for themselves. */
export interface NewMyPayInput {
  date: string;
  kind: PayInputKind;
  amount?: Cents | null;
  note?: string | null;
}

/** Which information return a year-end form is (crates/core/src/year_end.rs FormKind). */
export type YearEndFormKind = "w2" | "nec1099";

/** Where a year-end form is in its life (crates/core/src/year_end.rs FormStatus). */
export type YearEndFormStatus = "not_started" | "data_ready" | "filed" | "delivered" | "corrected";

/** A tax form for one tax year (GET /me/tax-forms, which lists only forms with a document attached). */
export interface YearEndForm {
  id: Uuid;
  organization_id: Uuid;
  tax_year: number;
  legal_employer_id: Uuid;
  worker_id: Uuid;
  kind: YearEndFormKind;
  status: YearEndFormStatus;
  /** W-2 wages or 1099-NEC nonemployee compensation, in cents. */
  box1_or_wages: Cents;
  /** The filed PDF. Download it from GET /documents/{document_id}/content. */
  document_id: Uuid | null;
  notes: string | null;
  updated_by: Uuid;
  created_at: string;
  updated_at: string;
}

// WP-412: pay runs, pay inputs, contractor payments, year-end, export profiles (crates/core/src/{pay_runs,pay_calc,pay_inputs,contractor_payments,year_end,exports}.rs)

/** Pay run lifecycle (crates/core/src/pay_runs.rs PayRunStatus). */

/** What a pay line pays for (crates/core/src/pay_calc.rs EarningType). */
export type PayEarningType =
  | "regular"
  | "overtime"
  | "per_event"
  | "per_shift"
  | "daily"
  | "salary"
  | "project_fee"
  | "per_unit"
  | "commission"
  | "bonus"
  | "reimbursement"
  | "time_off_paid"
  | "holiday"
  | "adjustment"
  | "minimum_wage_make_up"
  | "retro";

/** One pay line (crates/core/src/pay_calc.rs PayLineOut). `rate` is cents per hour for hourly lines, cents per unit for unit lines. */
export interface PayLineOut {
  earning: PayEarningType;
  role_id: Uuid | null;
  minutes: Minutes | null;
  quantity: number | null;
  rate: Cents | null;
  amount: Cents;
  explanation: string;
  source_ids: Uuid[];
}

/** A pay run for one pay period and legal employer (GET/POST /pay-runs, lock). */
export interface PayRun {
  id: Uuid;
  organization_id: Uuid;
  pay_period_id: Uuid;
  legal_employer_id: Uuid;
  status: PayRunStatus;
  /** Sum of every worker's gross for the run, including retro lines, in cents. */
  gross_total: Cents;
  worker_count: number;
  created_by: Uuid;
  locked_by: Uuid | null;
  locked_at: string | null;
  notes: string | null;
  created_at: string;
  updated_at: string;
}

/** One week inside a worker's pay (crates/core/src/pay_runs.rs WeekSummary). */
export interface PayRunWeek {
  /** "YYYY-MM-DD" */
  week_start: string;
  total_minutes: Minutes;
  regular_minutes: Minutes;
  overtime_minutes: Minutes;
  straight_time: Cents;
  regular_rate_per_hour: Cents;
  overtime_premium: Cents;
  explanation: string[];
}

/** One worker's totals in a run (PayRunDetail.workers). */
export interface PayRunWorkerTotal {
  worker_id: Uuid;
  worker_type: WorkerType;
  gross: Cents;
  worked_minutes: Minutes;
  warnings: string[];
}

/** GET /pay-runs/{id} and the response of POST /pay-runs/{id}/build: the run plus per-worker totals. */
export interface PayRunDetail extends PayRun {
  workers: PayRunWorkerTotal[];
}

/** A stored pay line of a run: the line fields flattened next to its ids. */
export interface PayRunLine extends PayLineOut {
  id: Uuid;
  pay_run_id: Uuid;
  worker_id: Uuid;
  position: number;
  for_period_id: Uuid | null;
}

/** GET /pay-runs/{id}/workers/{worker_id}. */
export interface PayRunWorkerDetail {
  pay_run_id: Uuid;
  worker_id: Uuid;
  worker_type: WorkerType;
  gross: Cents;
  worked_minutes: Minutes;
  lines: PayRunLine[];
  weeks: PayRunWeek[];
  warnings: string[];
}

/** POST /pay-runs body. */
export interface PayRunNew {
  pay_period_id: Uuid;
  notes?: string | null;
}

/** Kind of a pay input, tagged by `type` (crates/core/src/pay_inputs.rs InputKind). */

/** Where a pay input is in its life (crates/core/src/pay_inputs.rs InputStatus). */

/** One pay input (GET/POST /pay-inputs). `amount` is cents; absent for commission sales and units. */
export interface PayInput {
  id: Uuid;
  organization_id: Uuid;
  worker_id: Uuid;
  /** "YYYY-MM-DD". For a collected commission sale this is the payment date. */
  date: string;
  kind: PayInputKind;
  amount: Cents | null;
  note: string | null;
  status: PayInputStatus;
  pay_run_id: Uuid | null;
  created_by: Uuid;
  decided_by: Uuid | null;
  decided_at: string | null;
  created_at: string;
  updated_at: string;
}

/** POST /pay-inputs body. */
export interface PayInputNew {
  worker_id: Uuid;
  /** "YYYY-MM-DD" */
  date: string;
  kind: PayInputKind;
  amount?: Cents | null;
  note?: string | null;
}

/** How a contractor was paid (crates/core/src/contractor_payments.rs Method). */

/** A payment to a contractor (GET/POST /contractor-payments). */
export interface ContractorPayment {
  id: Uuid;
  organization_id: Uuid;
  worker_id: Uuid;
  legal_employer_id: Uuid;
  /** "YYYY-MM-DD" */
  paid_on: string;
  amount: Cents;
  method: ContractorPaymentMethod;
  reference: string | null;
  memo: string | null;
  work_log_ids: Uuid[];
  event_ids: Uuid[];
  reportable_1099: boolean;
  voided: boolean;
  void_reason: string | null;
  created_by: Uuid;
  created_at: string;
  updated_at: string;
}

/** POST /contractor-payments body. */
export interface ContractorPaymentNew {
  worker_id: Uuid;
  legal_employer_id: Uuid;
  /** "YYYY-MM-DD" */
  paid_on: string;
  amount: Cents;
  method: ContractorPaymentMethod;
  reference?: string | null;
  memo?: string | null;
  work_log_ids?: Uuid[];
  event_ids?: Uuid[];
  reportable_1099?: boolean | null;
}

/** Which information return a year-end form is (crates/core/src/year_end.rs FormKind). */

/** Where a year-end form is in its life (crates/core/src/year_end.rs FormStatus). */

/** One tax form for one worker, legal employer and tax year (GET /year-end/{year}). */
export interface YearEndForm {
  id: Uuid;
  organization_id: Uuid;
  tax_year: number;
  legal_employer_id: Uuid;
  worker_id: Uuid;
  kind: YearEndFormKind;
  status: YearEndFormStatus;
  /** Wages (W-2) or nonemployee compensation (1099-NEC), in cents. */
  box1_or_wages: Cents;
  document_id: Uuid | null;
  notes: string | null;
  updated_by: Uuid;
  created_at: string;
  updated_at: string;
}

/** How many forms of one kind are in one status (YearEndSummary.counts). */
export interface YearEndCount {
  kind: YearEndFormKind;
  status: YearEndFormStatus;
  count: number;
}

/** One worker's total for one kind across the year (YearEndSummary.totals). */
export interface YearEndWorkerTotal {
  worker_id: Uuid;
  kind: YearEndFormKind;
  total: Cents;
}

/** GET /year-end/{year}/summary. Organization-wide, not filtered by legal employer. */
export interface YearEndSummary {
  tax_year: number;
  counts: YearEndCount[];
  totals: YearEndWorkerTotal[];
}

/** Columns an export profile can print (crates/core/src/exports.rs Column). */
export type ExportColumnKey =
  | "worker_name"
  | "legal_last_name"
  | "legal_first_name"
  | "employee_type"
  | "email"
  | "external_id"
  | "earning_code"
  | "earning_name"
  | "hours"
  | "rate"
  | "amount"
  | "period_start"
  | "period_end"
  | "pay_date"
  | "role"
  | "memo";

/** One printed column and its header (crates/core/src/exports.rs ColumnSpec). */
export interface ExportColumnSpec {
  column: ExportColumnKey;
  header: string;
}

/** Layout of an export: one line per earning, or one row per worker (crates/core/src/exports.rs Granularity). */
export type ExportGranularity = "line_per_earning" | "row_per_worker";

/** An export profile. Built-in profiles (`builtin: true`) are read only. */
export interface ExportProfile {
  id: Uuid;
  organization_id: Uuid;
  name: string;
  columns: ExportColumnSpec[];
  granularity: ExportGranularity;
  /** Payroll code per earning type. Only the codes that are set appear. */
  earning_codes: Partial<Record<PayEarningType, string>>;
  include_contractors: boolean;
  /** strftime pattern, e.g. "%m/%d/%Y". */
  date_format: string;
  builtin: boolean;
  created_at: string;
  updated_at: string;
}

/** POST /export-profiles body. */
export interface ExportProfileNew {
  name: string;
  columns: ExportColumnSpec[];
  granularity: ExportGranularity;
  earning_codes?: Partial<Record<PayEarningType, string>>;
  include_contractors?: boolean;
  date_format?: string;
}

/** PATCH /export-profiles/{id} body. Only the fields sent change. */
export interface ExportProfileUpdate {
  name?: string;
  columns?: ExportColumnSpec[];
  granularity?: ExportGranularity;
  earning_codes?: Partial<Record<PayEarningType, string>>;
  include_contractors?: boolean;
  date_format?: string;
}
