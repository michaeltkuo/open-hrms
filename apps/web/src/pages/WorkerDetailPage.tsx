/** Worker detail: summary, then tabs for profile and history, pay, time off, onboarding, performance, training and
 * offboarding. Profile edits (PATCH) and personnel action requests open in drawers; sensitive data stays hidden until revealed. */
import { useState, type ReactNode } from "react";
import { Link, useParams, useSearchParams } from "react-router-dom";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Eye, FilePen, Pencil } from "lucide-react";
import { ApiError, api, get, patch, post } from "../lib/api";
import type {
  ActionType,
  Address,
  ChangeField,
  ContractorEntity,
  Department,
  EmploymentChange,
  FlsaStatus,
  LegalEmployer,
  NewPersonnelAction,
  PersonnelAction,
  SensitiveData,
  TinType,
  UpdateWorkerProfile,
  Worker,
  WorkerStatus,
  WorkerType,
  WorkLocation,
} from "../lib/types";
import {
  Alert,
  Avatar,
  Badge,
  Button,
  DescriptionList,
  Drawer,
  ErrorBanner,
  Field,
  PageHeader,
  Section,
  StatusBadge,
  Tabs,
  US_STATES,
  humanize,
} from "../components/ui";
import { AgreementsPanel } from "../components/AgreementsPanel";
import { OnboardingPanel } from "../components/OnboardingPanel";
import { TimeOffPanel, canReadTimeOff, useCurrentUser } from "../components/TimeOffPanel";
import { PerformancePanel, feedbackNotesQuery } from "../components/PerformancePanel";
import { CorrectivePanel, correctiveActionsQuery } from "../components/CorrectivePanel";
import { TrainingPanel, trainingStandingQuery } from "../components/TrainingPanel";
import { OffboardingPanel, offboardingCasesQuery } from "../components/OffboardingPanel";
import { workerName } from "./WorkersPage";
import { ACTION_LABELS, ACTION_TYPES, ActionsTable, ALLOWED_FIELDS, DEFAULT_STATUS } from "./PersonnelActionsPage";

const orNull = (s: string) => (s.trim() === "" ? null : s.trim());
const isForbidden = (e: unknown) => e instanceof ApiError && e.status === 403;

type TabKey = "overview" | "pay" | "time-off" | "onboarding" | "performance" | "training" | "offboarding";

export function WorkerDetailPage() {
  const { id = "" } = useParams();
  const worker = useQuery({ queryKey: ["worker", id], queryFn: () => get<Worker>(`/workers/${id}`), enabled: !!id });
  const employers = useQuery({ queryKey: ["legal-employers"], queryFn: () => get<LegalEmployer[]>("/legal-employers") });
  const locations = useQuery({ queryKey: ["work-locations"], queryFn: () => get<WorkLocation[]>("/work-locations") });
  const departments = useQuery({ queryKey: ["departments"], queryFn: () => get<Department[]>("/departments") });
  const workers = useQuery({ queryKey: ["workers"], queryFn: () => get<Worker[]>("/workers") });

  // Same queries the panels run (deduplicated by key), used only to hide tabs the API forbids.
  const me = useCurrentUser();
  const notes = useQuery({ ...feedbackNotesQuery(id), enabled: !!id });
  const corrective = useQuery({ ...correctiveActionsQuery(id), enabled: !!id });
  const training = useQuery({ ...trainingStandingQuery(id), enabled: !!id });
  const offboarding = useQuery({ ...offboardingCasesQuery(id), enabled: !!id });

  const [params, setParams] = useSearchParams();
  const [editingProfile, setEditingProfile] = useState(false);
  const [requesting, setRequesting] = useState(false);
  const [requested, setRequested] = useState(false);

  if (worker.error) return <><PageHeader title="Worker" back={{ to: "/workers", label: "Workers" }} /><ErrorBanner error={worker.error} /></>;
  if (!worker.data) return <p className="muted">Loading…</p>;
  const w = worker.data;
  const employer = employers.data?.find((e) => e.id === w.legal_employer_id)?.name ?? "—";
  const location = locations.data?.find((l) => l.id === w.home_location_id)?.name ?? "—";
  const department = departments.data?.find((d) => d.id === w.department_id)?.name ?? "—";
  const managerRow = workers.data?.find((m) => m.id === w.manager_id);
  const manager = managerRow ? <Link to={`/workers/${managerRow.id}`}>{workerName(managerRow)}</Link> : "—";

  const tabs: { key: TabKey; label: string; show: boolean }[] = [
    { key: "overview", label: "Overview", show: true },
    { key: "pay", label: "Pay", show: true },
    { key: "time-off", label: "Time off", show: canReadTimeOff(me.data, w.id) },
    { key: "onboarding", label: "Onboarding", show: true },
    { key: "performance", label: "Performance", show: !(isForbidden(notes.error) && isForbidden(corrective.error)) },
    { key: "training", label: "Training", show: !isForbidden(training.error) },
    { key: "offboarding", label: "Offboarding", show: !isForbidden(offboarding.error) },
  ];
  const visible = tabs.filter((t) => t.show);
  const requestedTab = params.get("tab");
  const tab: TabKey = visible.find((t) => t.key === requestedTab)?.key ?? "overview";
  const setTab = (k: TabKey) =>
    setParams(
      (p) => {
        const next = new URLSearchParams(p);
        if (k === "overview") next.delete("tab");
        else next.set("tab", k);
        return next;
      },
      { replace: true },
    );

  const facts: [ReactNode, ReactNode][] = [
    ["Type", humanize(w.worker_type)],
    [w.worker_type === "contractor" ? "Contracting entity" : "Legal employer", employer],
    ["Home location", location],
    ["Department", department],
    ["Manager", manager],
    ...(w.worker_type === "employee"
      ? ([["FLSA status", w.flsa_status ? humanize(w.flsa_status) : "—"]] as [ReactNode, ReactNode][])
      : ([
          ["Contractor is", w.contractor_entity ? humanize(w.contractor_entity) : "—"],
          ["Business name", w.business_name ?? "—"],
        ] as [ReactNode, ReactNode][])),
    ["Start date", w.start_date ?? "—"],
    ["End date", w.end_date ?? "—"],
    ["TIN (last 4)", w.tin_last4 ? `•••• ${w.tin_last4}` : "—"],
  ];

  /** Every panel stays mounted so its form state and queries survive tab switches; only the active one is shown. */
  const panel = (key: TabKey, children: ReactNode) => (
    <div role="tabpanel" hidden={tab !== key}>
      {children}
    </div>
  );

  return (
    <>
      <PageHeader
        title={workerName(w)}
        back={{ to: "/workers", label: "Workers" }}
        action={
          <>
            <Button variant="secondary" icon={Pencil} onClick={() => setEditingProfile(true)}>Edit profile</Button>
            <Button icon={FilePen} onClick={() => { setRequested(false); setRequesting(true); }}>Request change</Button>
          </>
        }
      />
      {requested && (
        <Alert tone="success">
          Request submitted. It takes effect on its effective date once approved. See{" "}
          <Link to="/personnel-actions">Personnel actions</Link>.
        </Alert>
      )}

      <Section>
        <div className="inline mb-4">
          <Avatar name={workerName(w)} size="lg" />
          <div>
            <div className="inline">
              <StatusBadge status={w.status} />
              <Badge dot={false}>{humanize(w.worker_type)}</Badge>
            </div>
            {w.email && <div className="subtle mt-2">{w.email}</div>}
          </div>
        </div>
        <DescriptionList layout="grid" items={facts} />
      </Section>

      <div className="mt-6">
        <Tabs label="Worker sections" tabs={visible.map(({ key, label }) => ({ key, label }))} value={tab} onChange={setTab} />
      </div>

      {panel(
        "overview",
        <div className="stack">
          <ProfileSummary worker={w} onEdit={() => setEditingProfile(true)} />
          <HistoryCard workerId={w.id} />
          <SensitivePanel workerId={w.id} />
        </div>,
      )}
      {panel("pay", <AgreementsPanel workerId={w.id} workerType={w.worker_type} />)}
      {panel("time-off", <TimeOffPanel workerId={w.id} />)}
      {panel("onboarding", <OnboardingPanel workerId={w.id} />)}
      {panel(
        "performance",
        <div className="stack">
          <PerformancePanel workerId={w.id} />
          <CorrectivePanel workerId={w.id} />
        </div>,
      )}
      {panel("training", <TrainingPanel workerId={w.id} />)}
      {panel("offboarding", <OffboardingPanel workerId={w.id} />)}

      <Drawer open={editingProfile} onClose={() => setEditingProfile(false)} title="Edit profile" wide>
        {/* Keyed on updated_at so the form re-initializes from the server after each save. */}
        <ProfileForm key={w.updated_at} worker={w} onDone={() => setEditingProfile(false)} />
      </Drawer>
      <Drawer
        open={requesting}
        onClose={() => setRequesting(false)}
        title="Request a change"
        description="Takes effect on its effective date once approved."
        wide
      >
        <RequestChangeForm
          worker={w}
          onDone={() => {
            setRequesting(false);
            setRequested(true);
          }}
          onCancel={() => setRequesting(false)}
        />
      </Drawer>
    </>
  );
}

/** Read-only contact details; editing opens the profile drawer. */
function ProfileSummary({ worker: w, onEdit }: { worker: Worker; onEdit: () => void }) {
  const legal = [w.legal_first_name, w.legal_middle_name, w.legal_last_name].filter(Boolean).join(" ");
  const a = w.address;
  const address = a ? (
    <>
      {a.line1}
      {a.line2 && <>, {a.line2}</>}
      <br />
      {a.city}, {a.state} {a.postal_code}
    </>
  ) : (
    "—"
  );
  return (
    <Section title="Profile" action={<Button variant="secondary" size="sm" icon={Pencil} onClick={onEdit}>Edit</Button>}>
      <DescriptionList
        items={[
          ["Legal name", legal],
          ["Preferred name", w.preferred_name ?? "—"],
          ["Email", w.email ?? "—"],
          ["Phone", w.phone ?? "—"],
          ["Address", address],
        ]}
      />
    </Section>
  );
}

function HistoryCard({ workerId }: { workerId: string }) {
  const history = useQuery({
    queryKey: ["worker-history", workerId],
    queryFn: () => get<PersonnelAction[]>(`/workers/${workerId}/history`),
  });
  return (
    <Section
      title="History"
      description={<>Status and employment changes. All requests are under <Link to="/personnel-actions">Personnel actions</Link>.</>}
    >
      <ErrorBanner error={history.error} />
      <ActionsTable rows={history.data ?? []} empty="No personnel actions for this worker yet." />
    </Section>
  );
}

/** Empty choice for an optional select: leave the current value alone. */
const KEEP = "";
/** Choice that clears a nullable field (sent as null). */
const CLEAR = "__clear__";

const LABEL_FOR: Record<ChangeField, string> = {
  status: "Status",
  start_date: "Start date",
  end_date: "End date",
  worker_type: "Worker type",
  legal_employer_id: "Legal employer",
  home_location_id: "Home location",
  department_id: "Department",
  manager_id: "Manager",
  flsa_status: "FLSA status",
  contractor_entity: "Contractor is",
  business_name: "Business name",
};

const WORKER_STATUSES: WorkerStatus[] = ["candidate", "onboarding", "active", "inactive", "terminated"];
const REASON_SUGGESTIONS = ["new_hire", "merit", "promotion", "relocation", "transfer", "voluntary_resignation", "leave_of_absence", "return_from_leave"];

type RequestForm = {
  action_type: ActionType;
  effective_date: string;
  reason_code: string;
  notes: string;
  status: string;
  start_date: string;
  end_date: string;
  worker_type: WorkerType;
  legal_employer_id: string;
  home_location_id: string;
  department_id: string;
  manager_id: string;
  flsa_status: string;
  contractor_entity: string;
  business_name: string;
};

const today = () => new Date().toISOString().slice(0, 10);

/** A fresh form for `type`. Status and worker type start from the defaults for that action. */
function initialForm(w: Worker, type: ActionType, keep?: Pick<RequestForm, "effective_date" | "reason_code" | "notes">): RequestForm {
  return {
    action_type: type,
    effective_date: keep?.effective_date ?? today(),
    reason_code: keep?.reason_code ?? "",
    notes: keep?.notes ?? "",
    status: DEFAULT_STATUS[type] ?? w.status,
    start_date: "",
    end_date: "",
    worker_type: w.worker_type,
    legal_employer_id: KEEP,
    home_location_id: KEEP,
    department_id: KEEP,
    manager_id: KEEP,
    flsa_status: KEEP,
    contractor_entity: KEEP,
    business_name: "",
  };
}

/** Builds the `change` for the chosen type. Only fields that type allows are sent, and only when set. */
function buildChange(f: RequestForm): EmploymentChange {
  const allowed = ALLOWED_FIELDS[f.action_type];
  const has = (k: ChangeField) => allowed.includes(k);
  const c: EmploymentChange = {};
  if (has("status")) c.status = f.status as WorkerStatus;
  if (has("worker_type")) c.worker_type = f.worker_type;
  if (has("start_date") && f.start_date) c.start_date = f.start_date;
  // A rehire clears end_date on the server; a termination sets it.
  if (has("end_date") && f.action_type === "termination" && f.end_date) c.end_date = f.end_date;
  if (has("legal_employer_id") && f.legal_employer_id) c.legal_employer_id = f.legal_employer_id;
  const home = nullable<string>(f.home_location_id);
  if (has("home_location_id") && home !== undefined) c.home_location_id = home;
  const dept = nullable<string>(f.department_id);
  if (has("department_id") && dept !== undefined) c.department_id = dept;
  const mgr = nullable<string>(f.manager_id);
  if (has("manager_id") && mgr !== undefined) c.manager_id = mgr;
  const flsa = nullable<FlsaStatus>(f.flsa_status);
  if (has("flsa_status") && flsa !== undefined) c.flsa_status = flsa;
  const entity = nullable<ContractorEntity>(f.contractor_entity);
  if (has("contractor_entity") && entity !== undefined) c.contractor_entity = entity;
  if (has("business_name") && f.business_name.trim() !== "") c.business_name = f.business_name.trim();
  return c;
}

/** KEEP → undefined (omit), CLEAR → null, otherwise the value. */
function nullable<T extends string>(v: string): T | null | undefined {
  if (v === KEEP) return undefined;
  return v === CLEAR ? null : (v as T);
}

function RequestChangeForm({ worker: w, onDone, onCancel }: { worker: Worker; onDone: () => void; onCancel: () => void }) {
  const qc = useQueryClient();
  const [form, setForm] = useState<RequestForm>(() => initialForm(w, "role_change"));
  const employers = useQuery({ queryKey: ["legal-employers"], queryFn: () => get<LegalEmployer[]>("/legal-employers") });
  const locations = useQuery({ queryKey: ["work-locations"], queryFn: () => get<WorkLocation[]>("/work-locations") });
  const departments = useQuery({ queryKey: ["departments"], queryFn: () => get<Department[]>("/departments") });
  const workers = useQuery({ queryKey: ["workers"], queryFn: () => get<Worker[]>("/workers") });

  const allowed = ALLOWED_FIELDS[form.action_type];
  const has = (k: ChangeField) => allowed.includes(k);
  // The worker type after this change: the form's choice when it is shown, otherwise the current one.
  const shownType = has("worker_type") ? form.worker_type : w.worker_type;
  const isContractor = shownType === "contractor";

  const submit = useMutation({
    mutationFn: () => {
      const body: NewPersonnelAction = {
        worker_id: w.id,
        action_type: form.action_type,
        effective_date: form.effective_date,
        reason_code: form.reason_code.trim(),
        notes: orNull(form.notes),
        change: buildChange(form),
      };
      return post<PersonnelAction>("/personnel-actions", body);
    },
    onSuccess: () => {
      setForm((f) => initialForm(w, f.action_type, { effective_date: today(), reason_code: "", notes: "" }));
      qc.invalidateQueries({ queryKey: ["personnel-actions"] });
      qc.invalidateQueries({ queryKey: ["worker-history", w.id] });
      onDone();
    },
  });

  const err = submit.error instanceof ApiError ? submit.error : null;
  const set = (patchForm: Partial<RequestForm>) => setForm({ ...form, ...patchForm });
  const changeType = (t: ActionType) => setForm({ ...initialForm(w, t, form), action_type: t });

  /** A select over an id list, with "keep" and "clear" choices. */
  const optionalSelect = (field: "home_location_id" | "department_id" | "manager_id", options: { id: string; label: string }[]) => (
    <Field label={LABEL_FOR[field]} error={err?.field(`change.${field}`)}>
      <select value={form[field]} onChange={(e) => set({ [field]: e.target.value } as Partial<RequestForm>)}>
        <option value={KEEP}>Keep current</option>
        <option value={CLEAR}>Clear</option>
        {options.map((o) => <option key={o.id} value={o.id}>{o.label}</option>)}
      </select>
    </Field>
  );

  return (
    <form className="form" onSubmit={(e) => { e.preventDefault(); submit.mutate(); }}>
      <ErrorBanner error={err} />
      <div className="row">
        <Field label="Action" error={err?.field("action_type")}>
          <select value={form.action_type} onChange={(e) => changeType(e.target.value as ActionType)}>
            {ACTION_TYPES.map((t) => <option key={t} value={t}>{ACTION_LABELS[t]}</option>)}
          </select>
        </Field>
        <Field label="Effective date" error={err?.field("effective_date")}>
          <input type="date" value={form.effective_date} onChange={(e) => set({ effective_date: e.target.value })} />
        </Field>
        <Field label="Reason code" error={err?.field("reason_code")}>
          <input list="reason-codes" value={form.reason_code} onChange={(e) => set({ reason_code: e.target.value })} />
          <datalist id="reason-codes">
            {REASON_SUGGESTIONS.map((r) => <option key={r} value={r} />)}
          </datalist>
        </Field>
      </div>

      {has("status") && (
        <Field label="Status" error={err?.field("change.status")}>
          <select value={form.status} onChange={(e) => set({ status: e.target.value })}>
            {WORKER_STATUSES.map((s) => <option key={s} value={s}>{humanize(s)}</option>)}
          </select>
        </Field>
      )}
      {(has("start_date") || form.action_type === "termination") && (
        <div className="row">
          {has("start_date") && (
            <Field label="Start date" error={err?.field("change.start_date")}>
              <input type="date" value={form.start_date} onChange={(e) => set({ start_date: e.target.value })} />
            </Field>
          )}
          {form.action_type === "termination" && (
            <Field label="End date (required)" error={err?.field("change.end_date")}>
              <input type="date" value={form.end_date} onChange={(e) => set({ end_date: e.target.value })} />
            </Field>
          )}
        </div>
      )}
      {has("worker_type") && (
        <Field label="Worker type" error={err?.field("change.worker_type")}>
          <select value={form.worker_type} onChange={(e) => set({ worker_type: e.target.value as WorkerType })}>
            <option value="employee">Employee</option>
            <option value="contractor">Contractor</option>
          </select>
        </Field>
      )}
      {has("legal_employer_id") && (
        <Field label={isContractor ? "Contracting entity" : "Legal employer"} error={err?.field("change.legal_employer_id")}>
          <select value={form.legal_employer_id} onChange={(e) => set({ legal_employer_id: e.target.value })}>
            <option value={KEEP}>Keep current</option>
            {(employers.data ?? []).map((e) => <option key={e.id} value={e.id}>{e.name}</option>)}
          </select>
        </Field>
      )}
      {has("home_location_id") && optionalSelect("home_location_id", (locations.data ?? []).map((l) => ({ id: l.id, label: l.name })))}
      {has("department_id") && optionalSelect("department_id", (departments.data ?? []).map((d) => ({ id: d.id, label: d.name })))}
      {has("manager_id") && optionalSelect("manager_id", (workers.data ?? []).filter((m) => m.id !== w.id).map((m) => ({ id: m.id, label: workerName(m) })))}
      {has("flsa_status") && (
        <Field label="FLSA status" error={err?.field("change.flsa_status")}>
          <select value={form.flsa_status} onChange={(e) => set({ flsa_status: e.target.value })}>
            <option value={KEEP}>Keep current</option>
            <option value={CLEAR}>Clear</option>
            <option value="non_exempt">Non-exempt</option>
            <option value="exempt">Exempt</option>
          </select>
        </Field>
      )}
      {has("contractor_entity") && (
        <Field label="Contractor is" error={err?.field("change.contractor_entity")}>
          <select value={form.contractor_entity} onChange={(e) => set({ contractor_entity: e.target.value })}>
            <option value={KEEP}>Keep current</option>
            <option value={CLEAR}>Clear</option>
            <option value="individual">An individual</option>
            <option value="business">A business</option>
          </select>
        </Field>
      )}
      {has("business_name") && (
        <Field label="Business name" error={err?.field("change.business_name")}>
          <input value={form.business_name} onChange={(e) => set({ business_name: e.target.value })} />
        </Field>
      )}

      <Field label="Notes (optional)" error={err?.field("notes")}>
        <textarea rows={2} value={form.notes} onChange={(e) => set({ notes: e.target.value })} />
      </Field>
      <div className="form-actions">
        <button type="submit" disabled={submit.isPending}>Submit request</button>
        <Button variant="secondary" onClick={onCancel}>Cancel</Button>
      </div>
    </form>
  );
}

function ProfileForm({ worker: w, onDone }: { worker: Worker; onDone: () => void }) {
  const qc = useQueryClient();
  const [form, setForm] = useState({
    legal_first_name: w.legal_first_name,
    legal_middle_name: w.legal_middle_name ?? "",
    legal_last_name: w.legal_last_name,
    preferred_name: w.preferred_name ?? "",
    email: w.email ?? "",
    phone: w.phone ?? "",
    address: w.address ?? { line1: "", line2: "", city: "", state: "FL", postal_code: "" },
  });
  const setAddr = (k: keyof Address, v: string) => setForm({ ...form, address: { ...form.address, [k]: v } });

  const save = useMutation({
    mutationFn: () => {
      const body: UpdateWorkerProfile = {
        legal_first_name: form.legal_first_name,
        legal_middle_name: orNull(form.legal_middle_name),
        legal_last_name: form.legal_last_name,
        preferred_name: orNull(form.preferred_name),
        email: orNull(form.email),
        phone: orNull(form.phone),
        address: form.address.line1.trim() === "" ? null : { ...form.address, line2: orNull(form.address.line2 ?? "") },
      };
      return patch<Worker>(`/workers/${w.id}`, body);
    },
    onSuccess: () => {
      qc.invalidateQueries({ queryKey: ["worker", w.id] });
      qc.invalidateQueries({ queryKey: ["workers"] });
      onDone();
    },
  });
  const err = save.error instanceof ApiError ? save.error : null;

  return (
    <form className="form" onSubmit={(e) => { e.preventDefault(); save.mutate(); }}>
      {err && !err.fields.length && <ErrorBanner error={err} />}
      <div className="row">
        <Field label="Legal first name" error={err?.field("legal_first_name")}>
          <input value={form.legal_first_name} onChange={(e) => setForm({ ...form, legal_first_name: e.target.value })} />
        </Field>
        <Field label="Middle name" error={err?.field("legal_middle_name")}>
          <input value={form.legal_middle_name} onChange={(e) => setForm({ ...form, legal_middle_name: e.target.value })} />
        </Field>
        <Field label="Legal last name" error={err?.field("legal_last_name")}>
          <input value={form.legal_last_name} onChange={(e) => setForm({ ...form, legal_last_name: e.target.value })} />
        </Field>
      </div>
      <Field label="Preferred name" error={err?.field("preferred_name")}>
        <input value={form.preferred_name} onChange={(e) => setForm({ ...form, preferred_name: e.target.value })} />
      </Field>
      <div className="row">
        <Field label="Email" error={err?.field("email")}>
          <input type="email" value={form.email} onChange={(e) => setForm({ ...form, email: e.target.value })} />
        </Field>
        <Field label="Phone" error={err?.field("phone")}>
          <input value={form.phone} onChange={(e) => setForm({ ...form, phone: e.target.value })} />
        </Field>
      </div>
      <Field label="Address" error={err?.field("address.line1")}>
        <input value={form.address.line1} onChange={(e) => setAddr("line1", e.target.value)} />
      </Field>
      <div className="row">
        <Field label="City" error={err?.field("address.city")}>
          <input value={form.address.city} onChange={(e) => setAddr("city", e.target.value)} />
        </Field>
        <Field label="State" error={err?.field("address.state")}>
          <select value={form.address.state} onChange={(e) => setAddr("state", e.target.value)}>
            {US_STATES.map((s) => <option key={s}>{s}</option>)}
          </select>
        </Field>
        <Field label="ZIP" error={err?.field("address.postal_code")}>
          <input value={form.address.postal_code} onChange={(e) => setAddr("postal_code", e.target.value)} />
        </Field>
      </div>
      <div className="form-actions">
        <button type="submit" disabled={save.isPending}>Save profile</button>
        <Button variant="secondary" onClick={onDone}>Cancel</Button>
      </div>
    </form>
  );
}

function SensitivePanel({ workerId }: { workerId: string }) {
  const [revealed, setRevealed] = useState(false);
  const data = useQuery({
    queryKey: ["worker-sensitive", workerId],
    queryFn: () => get<SensitiveData>(`/workers/${workerId}/sensitive`),
    enabled: revealed,
  });

  return (
    <Section
      title="Sensitive data"
      description="Tax ID, date of birth and bank details."
      action={!revealed && <Button variant="secondary" size="sm" icon={Eye} onClick={() => setRevealed(true)}>Reveal</Button>}
    >
      {revealed && (
        <>
          <ErrorBanner error={data.error} />
          {data.data ? <SensitiveForm workerId={workerId} initial={data.data} /> : <p className="muted">Loading…</p>}
        </>
      )}
    </Section>
  );
}

/** PUT replaces the whole record, so every field is sent: empty fields are sent as null and cleared. */
function SensitiveForm({ workerId, initial }: { workerId: string; initial: SensitiveData }) {
  const qc = useQueryClient();
  const [form, setForm] = useState({
    tin: initial.tin ?? "",
    tin_type: (initial.tin_type ?? "") as TinType | "",
    date_of_birth: initial.date_of_birth ?? "",
    bank_routing: initial.bank_routing ?? "",
    bank_account: initial.bank_account ?? "",
  });

  const save = useMutation({
    mutationFn: () => {
      const body: SensitiveData = {
        tin: orNull(form.tin),
        tin_type: form.tin_type || null,
        date_of_birth: orNull(form.date_of_birth),
        bank_routing: orNull(form.bank_routing),
        bank_account: orNull(form.bank_account),
      };
      return api<Worker>("PUT", `/workers/${workerId}/sensitive`, body);
    },
    onSuccess: () => {
      qc.invalidateQueries({ queryKey: ["worker-sensitive", workerId] });
      qc.invalidateQueries({ queryKey: ["worker", workerId] });
    },
  });
  const err = save.error instanceof ApiError ? save.error : null;

  return (
    <form className="form" onSubmit={(e) => { e.preventDefault(); save.mutate(); }}>
      {err && !err.fields.length && <ErrorBanner error={err} />}
      <div className="row">
        <Field label="Tax ID (SSN or EIN)" error={err?.field("tin")}>
          <input value={form.tin} onChange={(e) => setForm({ ...form, tin: e.target.value })} />
        </Field>
        <Field label="Tax ID type" error={err?.field("tin_type")}>
          <select value={form.tin_type} onChange={(e) => setForm({ ...form, tin_type: e.target.value as TinType | "" })}>
            <option value="">None</option>
            <option value="ssn">SSN</option>
            <option value="ein">EIN</option>
          </select>
        </Field>
      </div>
      <Field label="Date of birth" error={err?.field("date_of_birth")}>
        <input type="date" value={form.date_of_birth} onChange={(e) => setForm({ ...form, date_of_birth: e.target.value })} />
      </Field>
      <div className="row">
        <Field label="Bank routing number" error={err?.field("bank_routing")}>
          <input value={form.bank_routing} onChange={(e) => setForm({ ...form, bank_routing: e.target.value })} />
        </Field>
        <Field label="Bank account number" error={err?.field("bank_account")}>
          <input value={form.bank_account} onChange={(e) => setForm({ ...form, bank_account: e.target.value })} />
        </Field>
      </div>
      <div className="form-actions">
        <button type="submit" disabled={save.isPending}>Save sensitive data</button>
        {save.isSuccess && <small className="muted">Saved.</small>}
      </div>
    </form>
  );
}
