/**
 * One offer: a new draft (/offers/new) or an existing one (/offers/:id). Draft offers are editable; sent and
 * accepted offers are read-only and show their dates and links. Built by WP-215.
 */
import { useState, type ReactNode } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link, useNavigate, useParams } from "react-router-dom";
import { ApiError, get, getToken, patch, post } from "../lib/api";
import type {
  AgreementCheckInput,
  AgreementCheckResult,
  AgreementLineInput,
  AgreementWarning,
  ContractorEntity,
  Department,
  FlsaStatus,
  JobRole,
  LegalEmployer,
  NewOffer,
  Offer,
  PayLineBasis,
  CommissionBase,
  Template,
  Worker,
  WorkLocation,
  WorkerType,
} from "../lib/types";
import { Eye, Plus, Send } from "lucide-react";
import { Alert, Button, DescriptionList, EmptyState, ErrorBanner, Field, PageHeader, Section, StatusBadge, Tabs } from "../components/ui";

// ---- Pay line editor (copied from AgreementsPanel so offers and agreements price the same way) ----

const BASES: { value: PayLineBasis; label: string }[] = [
  { value: "hourly", label: "Hourly" },
  { value: "per_event", label: "Per event" },
  { value: "per_shift", label: "Per shift" },
  { value: "daily", label: "Daily" },
  { value: "salary", label: "Salary" },
  { value: "project_fee", label: "Project fee" },
  { value: "per_unit", label: "Per unit" },
  { value: "commission", label: "Commission" },
];

/** One pay line as the form holds it. Money is typed in dollars; percent for commission. */
interface LineForm {
  roleId: string;
  basis: PayLineBasis;
  amount: string;
  unitLabel: string;
  commissionPercent: string;
  commissionBase: CommissionBase;
  overtimeEligible: boolean;
}

const newLine = (basis: PayLineBasis): LineForm => ({
  roleId: "",
  basis,
  amount: "",
  unitLabel: "",
  commissionPercent: "",
  commissionBase: "booked",
  overtimeEligible: false,
});

/** A saved line as the form holds it. Cents become dollars, basis points become a percent. */
const lineFrom = (l: AgreementLineInput): LineForm => ({
  roleId: l.role_id ?? "",
  basis: l.basis,
  amount: l.basis === "commission" ? "" : (l.amount / 100).toFixed(2),
  unitLabel: l.unit_label ?? "",
  commissionPercent: l.commission_bps === null ? "" : String(l.commission_bps / 100),
  commissionBase: l.commission_base ?? "booked",
  overtimeEligible: l.overtime_eligible,
});

/** Dollars typed by the user to integer cents. Non-numbers become 0, which validation rejects. */
const toCents = (dollars: string): number => {
  const n = parseFloat(dollars);
  return Number.isFinite(n) ? Math.round(n * 100) : 0;
};

/** Integer cents to a US dollar string. */
const money = (cents: number) => (cents / 100).toLocaleString("en-US", { style: "currency", currency: "USD" });

/** Today's date as "YYYY-MM-DD" in the user's local time. */
const today = () => {
  const d = new Date();
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
};

/** Form line to the API body. Fields that do not apply to the basis are sent as null. */
function toInput(l: LineForm): AgreementLineInput {
  const commission = l.basis === "commission";
  return {
    role_id: l.roleId || null,
    basis: l.basis,
    // A commission line has no fixed amount; the rate is in commission_bps.
    amount: commission ? 0 : toCents(l.amount),
    unit_label: l.basis === "per_unit" ? l.unitLabel.trim() : null,
    commission_bps: commission ? Math.round(parseFloat(l.commissionPercent) * 100) : null,
    commission_base: commission ? l.commissionBase : null,
    draw: null,
    overtime_eligible: l.overtimeEligible,
    description: null,
  };
}

/** A yellow-box sentence for one warning. `line` is 0-based, so the text says "Line N" from 1. */
function warningText(w: AgreementWarning): string {
  const n = w.line + 1;
  switch (w.kind) {
    case "below_minimum_wage":
      return `Line ${n}: the hourly rate is below the minimum wage of ${money(w.minimum)}.`;
    case "needs_overtime_handling":
      return `Line ${n}: a non-exempt employee is paid per event, shift, day or project without overtime eligibility.`;
    case "employee_basis_for_contractor":
      return `Line ${n}: a contractor on a salary basis implies employee status.`;
    default: {
      const unreachable: never = w;
      return String(unreachable);
    }
  }
}

/** Pay line editor: one fieldset per line, with add and remove. Disabled as a whole when read-only. */
function PayLinesEditor({
  lines,
  setLines,
  roles,
  defaultBasis,
  err,
}: {
  lines: LineForm[];
  setLines: (next: LineForm[]) => void;
  roles: JobRole[];
  defaultBasis: PayLineBasis;
  err: ApiError | null;
}) {
  const setLine = (i: number, patch: Partial<LineForm>) =>
    setLines(lines.map((l, idx) => (idx === i ? { ...l, ...patch } : l)));

  return (
    <>
      {lines.map((l, i) => (
        <fieldset key={i} className="checks">
          <legend>Pay line {i + 1}</legend>
          <Field label="Job role" error={err?.field(`pay_lines[${i}].role_id`)}>
            <select value={l.roleId} onChange={(e) => setLine(i, { roleId: e.target.value })}>
              <option value="">Default (any role)</option>
              {roles.map((r) => (
                <option key={r.id} value={r.id}>
                  {r.name}
                </option>
              ))}
            </select>
          </Field>
          <Field label="Basis">
            <select value={l.basis} onChange={(e) => setLine(i, { basis: e.target.value as PayLineBasis })}>
              {BASES.map((b) => (
                <option key={b.value} value={b.value}>
                  {b.label}
                </option>
              ))}
            </select>
          </Field>
          {l.basis === "commission" ? (
            <>
              <Field label="Commission (%)">
                <input inputMode="decimal" value={l.commissionPercent} onChange={(e) => setLine(i, { commissionPercent: e.target.value })} />
              </Field>
              <Field label="Commission base">
                <select value={l.commissionBase} onChange={(e) => setLine(i, { commissionBase: e.target.value as CommissionBase })}>
                  <option value="booked">Booked sales</option>
                  <option value="collected">Collected sales</option>
                </select>
              </Field>
            </>
          ) : (
            <Field label={l.basis === "per_unit" ? "Rate ($ per unit)" : "Amount ($)"}>
              <input inputMode="decimal" value={l.amount} onChange={(e) => setLine(i, { amount: e.target.value })} />
            </Field>
          )}
          {l.basis === "per_unit" && (
            <Field label="Unit label">
              <input placeholder="e.g. piece, mile" value={l.unitLabel} onChange={(e) => setLine(i, { unitLabel: e.target.value })} />
            </Field>
          )}
          <label className="field check">
            <input type="checkbox" checked={l.overtimeEligible} onChange={(e) => setLine(i, { overtimeEligible: e.target.checked })} />
            <span>Overtime eligible</span>
          </label>
          {lines.length > 1 && (
            <button type="button" className="link danger" onClick={() => setLines(lines.filter((_, idx) => idx !== i))}>
              Remove line
            </button>
          )}
        </fieldset>
      ))}
      <Button variant="secondary" size="sm" icon={Plus} disabled={lines.length >= 20} onClick={() => setLines([...lines, newLine(defaultBasis)])}>
        Add pay line
      </Button>
    </>
  );
}

// ---- Offer form ----

/** Everything the form holds. Dates are "YYYY-MM-DD" strings; empty means not chosen yet. */
interface OfferForm {
  candidateFirst: string;
  candidateLast: string;
  candidateEmail: string;
  workerType: WorkerType;
  flsa: FlsaStatus;
  contractorEntity: ContractorEntity;
  businessName: string;
  legalEmployerId: string;
  locationId: string;
  departmentId: string;
  managerId: string;
  templateId: string;
  roleIds: string[];
  lines: LineForm[];
  startDate: string;
  expiresOn: string;
  customClauses: string;
}

const MAX_ROLES = 10;

const emptyForm = (defaultBasis: PayLineBasis): OfferForm => ({
  candidateFirst: "",
  candidateLast: "",
  candidateEmail: "",
  workerType: "employee",
  flsa: "non_exempt",
  contractorEntity: "individual",
  businessName: "",
  legalEmployerId: "",
  locationId: "",
  departmentId: "",
  managerId: "",
  templateId: "",
  roleIds: [],
  lines: [newLine(defaultBasis)],
  startDate: "",
  expiresOn: "",
  customClauses: "",
});

const formFrom = (o: Offer): OfferForm => ({
  candidateFirst: o.candidate_first_name,
  candidateLast: o.candidate_last_name,
  candidateEmail: o.candidate_email,
  workerType: o.worker_type,
  flsa: o.flsa_status ?? "non_exempt",
  contractorEntity: o.contractor_entity ?? "individual",
  businessName: o.business_name ?? "",
  legalEmployerId: o.legal_employer_id,
  locationId: o.home_location_id ?? "",
  departmentId: o.department_id ?? "",
  managerId: o.manager_id ?? "",
  templateId: o.template_id,
  roleIds: o.role_ids,
  lines: o.pay_lines.length > 0 ? o.pay_lines.map(lineFrom) : [newLine(o.worker_type === "contractor" ? "project_fee" : "hourly")],
  startDate: o.start_date,
  expiresOn: o.expires_on,
  customClauses: o.custom_clauses ?? "",
});

/** The request body for create and for update. Fields that do not apply to the worker type are null. */
function toBody(f: OfferForm): NewOffer {
  const contractor = f.workerType === "contractor";
  return {
    candidate_first_name: f.candidateFirst.trim(),
    candidate_last_name: f.candidateLast.trim(),
    candidate_email: f.candidateEmail.trim(),
    worker_type: f.workerType,
    flsa_status: contractor ? null : f.flsa,
    contractor_entity: contractor ? f.contractorEntity : null,
    business_name: contractor && f.contractorEntity === "business" && f.businessName.trim() ? f.businessName.trim() : null,
    legal_employer_id: f.legalEmployerId,
    home_location_id: f.locationId || null,
    department_id: f.departmentId || null,
    manager_id: f.managerId || null,
    template_id: f.templateId,
    role_ids: f.roleIds,
    pay_lines: f.lines.map(toInput),
    start_date: f.startDate,
    expires_on: f.expiresOn,
    custom_clauses: f.customClauses.trim() ? f.customClauses : null,
  };
}

/** Fetches a protected endpoint with the bearer token. Frames cannot send the header, so letters are loaded this way. */
async function fetchProtected(path: string): Promise<string> {
  const token = getToken();
  const res = await fetch(`/api/v1${path}`, { headers: token ? { authorization: `Bearer ${token}` } : {} });
  if (!res.ok) throw new Error(`Request failed (HTTP ${res.status}).`);
  return res.text();
}

export function OfferEditPage() {
  const { id = "new" } = useParams();
  const isNew = id === "new";
  const offer = useQuery({ queryKey: ["offer", id], queryFn: () => get<Offer>(`/offers/${id}`), enabled: !isNew });

  if (!isNew && offer.error) {
    return (
      <>
        <PageHeader back={{ to: "/offers", label: "Offers" }} title="Offer" />
        <ErrorBanner error={offer.error} />
      </>
    );
  }
  if (!isNew && !offer.data) return <PageHeader back={{ to: "/offers", label: "Offers" }} title="Offer" />;
  // Remounting per offer id gives the editor fresh state from the saved offer.
  return <OfferEditor key={id} offer={isNew ? null : (offer.data ?? null)} />;
}

function OfferEditor({ offer }: { offer: Offer | null }) {
  const qc = useQueryClient();
  const navigate = useNavigate();
  const readOnly = offer !== null && offer.status !== "draft";

  const templates = useQuery({ queryKey: ["templates"], queryFn: () => get<Template[]>("/templates") });
  const employers = useQuery({ queryKey: ["legal-employers"], queryFn: () => get<LegalEmployer[]>("/legal-employers") });
  const locations = useQuery({ queryKey: ["work-locations"], queryFn: () => get<WorkLocation[]>("/work-locations") });
  const departments = useQuery({ queryKey: ["departments"], queryFn: () => get<Department[]>("/departments") });
  const roles = useQuery({ queryKey: ["job-roles"], queryFn: () => get<JobRole[]>("/job-roles") });
  const workers = useQuery({ queryKey: ["workers", "managers"], queryFn: () => get<Worker[]>("/workers?limit=1000") });

  const [form, setForm] = useState<OfferForm>(() => (offer ? formFrom(offer) : emptyForm("hourly")));
  const [letter, setLetter] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [actionError, setActionError] = useState<unknown>(null);
  const [tab, setTab] = useState<"details" | "letter">("details");

  const contractor = form.workerType === "contractor";
  const defaultBasis: PayLineBasis = contractor ? "project_fee" : "hourly";
  const employer = employers.data?.find((e) => e.id === form.legalEmployerId);
  const locationsHere = (locations.data ?? []).filter((l) => l.legal_employer_id === form.legalEmployerId);
  const location = locationsHere.find((l) => l.id === form.locationId);
  // Rules follow the work location's state, else the employer's.
  const stateCode = location?.address.state ?? employer?.address.state ?? "";
  const roleName = (rid: string) => roles.data?.find((r) => r.id === rid)?.name ?? "Unknown role";

  const checkBody: AgreementCheckInput = {
    worker_type: form.workerType,
    flsa_status: contractor ? null : form.flsa,
    state: stateCode,
    date: form.startDate || today(),
    lines: form.lines.map(toInput),
  };
  // Live check: re-runs whenever a pay line or the basis inputs change. Never blocks saving.
  const check = useQuery({
    queryKey: ["agreements-check", checkBody],
    queryFn: () => post<AgreementCheckResult>("/agreements/check", checkBody),
    enabled: stateCode !== "" && !readOnly,
  });

  const save = useMutation({
    mutationFn: () => {
      const body = toBody(form);
      if (offer) return patch<Offer>(`/offers/${offer.id}`, body);
      return post<Offer>("/offers", body);
    },
    onSuccess: (saved) => {
      setActionError(null);
      setNotice("Draft saved.");
      qc.invalidateQueries({ queryKey: ["offers"] });
      if (!offer) navigate(`/offers/${saved.id}`, { replace: true });
      else qc.setQueryData(["offer", saved.id], saved);
    },
    onError: setActionError,
  });

  const send = useMutation({
    mutationFn: () => post<Offer>(`/offers/${offer?.id ?? ""}/send`, {}),
    onSuccess: (sent) => {
      setNotice(`Offer sent to ${sent.candidate_email}.`);
      qc.setQueryData(["offer", sent.id], sent);
      qc.invalidateQueries({ queryKey: ["offers"] });
    },
    onError: setActionError,
  });

  const voidOffer = useMutation({
    mutationFn: (reason: string) => post<Offer>(`/offers/${offer?.id ?? ""}/void`, { reason }),
    onSuccess: (v) => {
      setNotice("Offer voided.");
      qc.setQueryData(["offer", v.id], v);
      qc.invalidateQueries({ queryKey: ["offers"] });
    },
    onError: setActionError,
  });

  const doPreview = async () => {
    if (!offer) return;
    setActionError(null);
    try {
      setLetter(await fetchProtected(`/offers/${offer.id}/letter`));
      setTab("letter");
    } catch (e) {
      setActionError(e);
    }
  };

  const doDownloadSigned = async (documentId: string, title: string) => {
    setActionError(null);
    try {
      const token = getToken();
      const res = await fetch(`/api/v1/documents/${documentId}/content`, {
        headers: token ? { authorization: `Bearer ${token}` } : {},
      });
      if (!res.ok) throw new Error(`Download failed (HTTP ${res.status}).`);
      const url = URL.createObjectURL(await res.blob());
      const a = document.createElement("a");
      a.href = url;
      a.download = title;
      a.click();
      window.setTimeout(() => URL.revokeObjectURL(url), 10_000);
    } catch (e) {
      setActionError(e);
    }
  };

  const doSend = () => {
    if (!offer) return;
    if (!window.confirm(`Send this offer to ${offer.candidate_email}? The letter is frozen once it is sent.`)) return;
    setNotice(null);
    send.mutate();
  };

  const doVoid = () => {
    if (!offer) return;
    const reason = window.prompt("Why is this offer being voided? A reason is required.");
    if (reason === null) return;
    if (reason.trim() === "") {
      setActionError(new Error("A reason is required to void an offer."));
      return;
    }
    setNotice(null);
    voidOffer.mutate(reason.trim());
  };

  const err = actionError instanceof ApiError ? actionError : null;
  const set = <K extends keyof OfferForm>(k: K, v: OfferForm[K]) => setForm((f) => ({ ...f, [k]: v }));
  const busy = save.isPending || send.isPending || voidOffer.isPending;

  const showLetterTab = offer !== null && (offer.status !== "void" || letter !== null);
  const fmt = (iso: string | null) => (iso ? new Date(iso).toLocaleString("en-US") : null);
  const summary: [ReactNode, ReactNode][] = [];
  if (offer) {
    summary.push(
      ["Status", <StatusBadge status={offer.status} />],
      ["Sent", fmt(offer.sent_at) ?? "Not sent"],
      ["Responded", fmt(offer.responded_at) ?? "—"],
      ["Start date", offer.start_date],
      ["Expires", offer.expires_on],
    );
    if (offer.decline_reason) summary.push(["Decline reason", offer.decline_reason]);
    if (offer.worker_id) summary.push(["Worker", <Link to={`/workers/${offer.worker_id}`}>Open worker record</Link>]);
    if (offer.document_id) {
      const documentId = offer.document_id;
      summary.push([
        "Signed document",
        <button type="button" className="link" onClick={() => doDownloadSigned(documentId, `offer-${offer.candidate_last_name}.html`)}>
          Download signed document
        </button>,
      ]);
    }
  }

  return (
    <>
      <PageHeader
        back={{ to: "/offers", label: "Offers" }}
        title={offer ? `${offer.candidate_first_name} ${offer.candidate_last_name}` : "New offer"}
        description={offer ? undefined : "Drafts can be edited until they are sent."}
        action={
          offer &&
          !readOnly && (
            <>
              <Button variant="ghost" onClick={doVoid} disabled={busy}>
                Void offer
              </Button>
              <Button icon={Send} onClick={doSend} disabled={busy}>
                Send offer
              </Button>
            </>
          )
        }
      />
      {notice && <Alert tone="success">{notice}</Alert>}
      {err && !err.fields.length && <ErrorBanner error={err} />}
      {err && err.fields.length > 0 && (
        <Alert tone="danger">
          <ul className="mt-0">
            {err.fields.map((f) => (
              <li key={`${f.field}-${f.message}`}>
                {f.field}: {f.message}
              </li>
            ))}
          </ul>
        </Alert>
      )}
      {!err && actionError !== null && <ErrorBanner error={actionError} />}

      {offer && (
        <Section>
          <DescriptionList layout="grid" items={summary} />
        </Section>
      )}

      {showLetterTab && (
        <div className="mt-6">
          <Tabs
            value={tab}
            onChange={setTab}
            tabs={[
              { key: "details", label: "Offer details" },
              { key: "letter", label: "Letter" },
            ]}
          />
        </div>
      )}

      {showLetterTab && tab === "letter" && (
        <Section
          title="Offer letter"
          action={
            offer.status !== "void" && (
              <Button variant="secondary" icon={Eye} onClick={doPreview} disabled={busy}>
                {readOnly ? "View letter" : "Preview letter"}
              </Button>
            )
          }
        >
          {letter !== null ? (
            <iframe title="Offer letter" sandbox="" srcDoc={letter} className="frame tall" />
          ) : (
            <EmptyState compact>Open the letter to see it here.</EmptyState>
          )}
        </Section>
      )}

      {(!showLetterTab || tab === "details") && (
        <form
          className={offer && !showLetterTab ? "mt-6" : undefined}
          onSubmit={(e) => {
            e.preventDefault();
            setNotice(null);
            setActionError(null);
            save.mutate();
          }}
        >
          {/* A disabled fieldset disables every control inside it: sent and accepted offers are read-only. */}
          <fieldset disabled={readOnly || busy} className="form stack">
            <Section title="Candidate">
              <div className="form">
                <div className="row">
                  <Field label="First name" error={err?.field("candidate_first_name")}>
                    <input value={form.candidateFirst} onChange={(e) => set("candidateFirst", e.target.value)} />
                  </Field>
                  <Field label="Last name" error={err?.field("candidate_last_name")}>
                    <input value={form.candidateLast} onChange={(e) => set("candidateLast", e.target.value)} />
                  </Field>
                </div>
                <Field label="Email" error={err?.field("candidate_email")}>
                  <input type="email" value={form.candidateEmail} onChange={(e) => set("candidateEmail", e.target.value)} />
                </Field>
              </div>
            </Section>

            <Section title="Engagement">
              <div className="form">
                <div className="row">
                  <Field label="Worker type" error={err?.field("worker_type")}>
                    <select value={form.workerType} onChange={(e) => set("workerType", e.target.value as WorkerType)}>
                      <option value="employee">Employee</option>
                      <option value="contractor">Contractor</option>
                    </select>
                  </Field>
                  {contractor ? (
                    <Field label="Contractor type" error={err?.field("contractor_entity")}>
                      <select value={form.contractorEntity} onChange={(e) => set("contractorEntity", e.target.value as ContractorEntity)}>
                        <option value="individual">Individual</option>
                        <option value="business">Business</option>
                      </select>
                    </Field>
                  ) : (
                    <Field label="FLSA status" error={err?.field("flsa_status")}>
                      <select value={form.flsa} onChange={(e) => set("flsa", e.target.value as FlsaStatus)}>
                        <option value="non_exempt">Non-exempt</option>
                        <option value="exempt">Exempt</option>
                      </select>
                    </Field>
                  )}
                </div>
                {contractor && form.contractorEntity === "business" && (
                  <Field label="Business name" error={err?.field("business_name")}>
                    <input value={form.businessName} onChange={(e) => set("businessName", e.target.value)} />
                  </Field>
                )}
                <Field label={contractor ? "Contracting entity" : "Legal employer"} error={err?.field("legal_employer_id")}>
                  <select
                    value={form.legalEmployerId}
                    onChange={(e) => setForm((f) => ({ ...f, legalEmployerId: e.target.value, locationId: "" }))}
                  >
                    <option value="">Choose…</option>
                    {(employers.data ?? []).map((e) => (
                      <option key={e.id} value={e.id}>
                        {e.name}
                      </option>
                    ))}
                  </select>
                </Field>
                <div className="row">
                  <Field label="Work location" error={err?.field("home_location_id")}>
                    <select value={form.locationId} onChange={(e) => set("locationId", e.target.value)}>
                      <option value="">None</option>
                      {locationsHere.map((l) => (
                        <option key={l.id} value={l.id}>
                          {l.name}
                        </option>
                      ))}
                    </select>
                  </Field>
                  <Field label="Department" error={err?.field("department_id")}>
                    <select value={form.departmentId} onChange={(e) => set("departmentId", e.target.value)}>
                      <option value="">None</option>
                      {(departments.data ?? []).map((d) => (
                        <option key={d.id} value={d.id}>
                          {d.name}
                        </option>
                      ))}
                    </select>
                  </Field>
                  <Field label="Manager" error={err?.field("manager_id")}>
                    <select value={form.managerId} onChange={(e) => set("managerId", e.target.value)}>
                      <option value="">None</option>
                      {(workers.data ?? []).map((w) => (
                        <option key={w.id} value={w.id}>
                          {w.preferred_name ?? w.legal_first_name} {w.legal_last_name}
                        </option>
                      ))}
                    </select>
                  </Field>
                </div>
                <Field label="Letter template" error={err?.field("template_id")}>
                  <select value={form.templateId} onChange={(e) => set("templateId", e.target.value)}>
                    <option value="">Choose…</option>
                    {(templates.data ?? [])
                      .filter((t) => t.active)
                      .map((t) => (
                        <option key={t.id} value={t.id}>
                          {t.name}
                        </option>
                      ))}
                  </select>
                </Field>
                <fieldset className="checks">
                  <legend>Job roles (up to {MAX_ROLES})</legend>
                  {(roles.data ?? []).map((r) => (
                    <label key={r.id} className="field check">
                      <input
                        type="checkbox"
                        checked={form.roleIds.includes(r.id)}
                        onChange={(e) =>
                          set(
                            "roleIds",
                            e.target.checked ? [...form.roleIds, r.id].slice(0, MAX_ROLES) : form.roleIds.filter((x) => x !== r.id),
                          )
                        }
                      />
                      <span>{r.name}</span>
                    </label>
                  ))}
                </fieldset>
              </div>
            </Section>

            <Section title="Pay" description={stateCode === "" ? "Choose a legal employer to see pay warnings." : undefined}>
              <div className="form">
                {check.data && check.data.errors.length > 0 && (
                  <Alert tone="danger" title="Fix these pay lines">
                    <ul>
                      {check.data.errors.map((x, i) => (
                        <li key={i}>
                          {x.field}: {x.message}
                        </li>
                      ))}
                    </ul>
                  </Alert>
                )}
                {check.data && check.data.warnings.length > 0 && (
                  <Alert tone="warning" title="Warnings (saved anyway)">
                    <ul>
                      {check.data.warnings.map((w, i) => (
                        <li key={i}>{warningText(w)}</li>
                      ))}
                    </ul>
                  </Alert>
                )}
                <PayLinesEditor lines={form.lines} setLines={(lines) => set("lines", lines)} roles={roles.data ?? []} defaultBasis={defaultBasis} err={err} />
                {form.lines.some((l) => l.roleId) && (
                  <p className="muted small">Roles priced: {[...new Set(form.lines.map((l) => l.roleId).filter(Boolean))].map(roleName).join(", ")}</p>
                )}
              </div>
            </Section>

            <Section title="Dates and terms">
              <div className="form">
                <div className="row">
                  <Field label="Start date" error={err?.field("start_date")}>
                    <input type="date" value={form.startDate} onChange={(e) => set("startDate", e.target.value)} />
                  </Field>
                  <Field label="Offer expires on" error={err?.field("expires_on")}>
                    <input type="date" value={form.expiresOn} onChange={(e) => set("expiresOn", e.target.value)} />
                  </Field>
                </div>
                <Field label="Custom clauses (optional)" error={err?.field("custom_clauses")}>
                  <textarea rows={5} value={form.customClauses} onChange={(e) => set("customClauses", e.target.value)} />
                </Field>
              </div>
            </Section>

            {!readOnly && (
              <div className="form-actions">
                <button type="submit">{offer ? "Save draft" : "Create draft"}</button>
                {offer && (
                  <Button variant="secondary" icon={Eye} onClick={doPreview}>
                    Preview letter
                  </Button>
                )}
              </div>
            )}
          </fieldset>
        </form>
      )}
    </>
  );
}
