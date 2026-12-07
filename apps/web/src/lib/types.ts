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

/** One pay line in a request body (POST /workers/{id}/agreements). Money is integer cents. */
export interface PayLineInput {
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
  lines: PayLineInput[];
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
