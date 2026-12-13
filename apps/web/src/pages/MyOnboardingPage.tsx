/** My onboarding: my checklist tasks (forms, uploads, acknowledgements) and my Tax ID. Built by WP-216. */
import { useState, type ReactNode } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link } from "react-router-dom";
import { ApiError, get, patch, post } from "../lib/api";
import type {
  DocumentCategory,
  FormDef,
  FormField,
  NewWorkerDocument,
  OnboardingChecklist,
  OnboardingCompleteInput,
  OnboardingTask,
  SensitiveTinPatch,
  TinType,
  Uuid,
  Worker,
  WorkerDocument,
} from "../lib/types";
import { ClipboardCheck, FileUp, PenLine } from "lucide-react";
import {
  Alert,
  Badge,
  Button,
  EmptyState,
  ErrorBanner,
  Field,
  PageHeader,
  StatusBadge,
  humanize,
} from "../components/ui";

const MAX_BYTES = 10 * 1024 * 1024;

const formatDay = (iso: string) =>
  new Date(`${iso}T00:00:00`).toLocaleDateString("en-US", { year: "numeric", month: "short", day: "numeric" });

type CompleteAsync = (id: Uuid, body: OnboardingCompleteInput) => Promise<unknown>;

export function MyOnboardingPage() {
  const qc = useQueryClient();
  const checklist = useQuery({
    queryKey: ["my-onboarding"],
    queryFn: () => get<OnboardingChecklist>("/me/onboarding"),
  });
  const worker = useQuery({ queryKey: ["me-worker"], queryFn: () => get<Worker>("/me/worker") });
  const forms = useQuery({ queryKey: ["forms"], queryFn: () => get<FormDef[]>("/forms") });

  const complete = useMutation({
    mutationFn: ({ id, body }: { id: Uuid; body: OnboardingCompleteInput }) =>
      post<OnboardingTask>(`/onboarding-tasks/${id}/complete`, body),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["my-onboarding"] }),
  });
  const completeAsync: CompleteAsync = (id, body) => complete.mutateAsync({ id, body });

  const noChecklist = checklist.error instanceof ApiError && checklist.error.status === 404;
  const data = checklist.data;
  const tasks = data?.tasks ?? [];
  const closed = tasks.filter((t) => t.status !== "open").length;

  return (
    <div className="worker-portal">
      <PageHeader
        title="My onboarding"
        back={{ to: "/me", label: "My home" }}
        description={data ? `Start date ${formatDay(data.start_date)}. ${closed} of ${tasks.length} done.` : undefined}
      />
      {!noChecklist && <ErrorBanner error={checklist.error} />}
      {noChecklist && <EmptyState icon={ClipboardCheck} title="You have no onboarding tasks yet." />}

      {tasks.map((task) => (
        <TaskCard
          key={task.id}
          task={task}
          forms={forms.data}
          formsError={forms.error}
          workerId={worker.data?.id}
          completeAsync={completeAsync}
          busy={complete.isPending && complete.variables?.id === task.id}
          error={complete.variables?.id === task.id ? complete.error : null}
        />
      ))}

      {worker.data && <TaxIdCard worker={worker.data} />}
    </div>
  );
}

/* ---------- one checklist task ---------- */

function TaskCard({
  task,
  forms,
  formsError,
  workerId,
  completeAsync,
  busy,
  error,
}: {
  task: OnboardingTask;
  forms: FormDef[] | undefined;
  formsError: unknown;
  workerId: Uuid | undefined;
  completeAsync: CompleteAsync;
  busy: boolean;
  error: unknown;
}) {
  const [expanded, setExpanded] = useState(false);
  const isOpen = task.status === "open";
  const isMine = task.assignee === "worker" && task.kind !== "employer";
  const form = task.form_key ? forms?.find((f) => f.key === task.form_key) : undefined;

  let action: ReactNode = null;
  if (!isOpen) {
    action =
      task.status === "done" && task.completed_at ? (
        <p className="muted">Done on {formatDay(task.completed_at.slice(0, 10))}</p>
      ) : null;
  } else if (!isMine) {
    action = <p className="muted">Your employer completes this step.</p>;
  } else if (task.kind === "acknowledgement") {
    action = (
      <p>
        <Link to="/me/policies">Review and acknowledge the policies</Link>
      </p>
    );
  } else if (task.kind === "form" && task.form_key) {
    action = (
      <>
        <Button variant={expanded ? "secondary" : "primary"} icon={PenLine} onClick={() => setExpanded((x) => !x)}>
          {expanded ? "Close form" : "Fill in form"}
        </Button>
        {expanded && (
          <>
            <ErrorBanner error={formsError} />
            {!form && !formsError && <p className="muted">Loading form…</p>}
            {form && (
              <FormPanel
                form={form}
                busy={busy}
                error={error}
                onSubmit={(body) => void completeAsync(task.id, body).catch(() => undefined)}
              />
            )}
          </>
        )}
      </>
    );
  } else if (task.kind === "upload") {
    action = (
      <>
        <Button variant={expanded ? "secondary" : "primary"} icon={FileUp} onClick={() => setExpanded((x) => !x)}>
          {expanded ? "Close upload" : "Upload document"}
        </Button>
        {expanded && (
          <UploadPanel task={task} workerId={workerId} completeAsync={completeAsync} busy={busy} error={error} />
        )}
      </>
    );
  } else {
    action = (
      <>
        <button type="button" disabled={busy} onClick={() => void completeAsync(task.id, {}).catch(() => undefined)}>
          {busy ? "Saving…" : "Mark done"}
        </button>
        <ErrorBanner error={error} />
      </>
    );
  }

  return (
    <section className="card portal-task">
      <div className="portal-task-head">
        <h2>{task.title}</h2>
        {isOpen ? (
          <Badge tone={task.required ? "warning" : "neutral"}>{task.required ? "Required" : "Optional"}</Badge>
        ) : (
          <StatusBadge status={task.status} label={task.status === "done" ? "Done" : "Waived"} />
        )}
      </div>
      {task.due_date && isOpen && <p className="muted">Due {formatDay(task.due_date)}</p>}
      {task.note && !isOpen && <p className="muted">{task.note}</p>}
      {action && <div className="portal-panel">{action}</div>}
    </section>
  );
}

/* ---------- a worker form (GET /forms) ---------- */

type FormValue = string | boolean;

function FormPanel({
  form,
  busy,
  error,
  onSubmit,
}: {
  form: FormDef;
  busy: boolean;
  error: unknown;
  onSubmit: (body: OnboardingCompleteInput) => void;
}) {
  const [values, setValues] = useState<Record<string, FormValue>>({});
  const [attest, setAttest] = useState(false);

  const set = (key: string, value: FormValue) => setValues((prev) => ({ ...prev, [key]: value }));
  const fieldError = (key: string) => (error instanceof ApiError ? error.field(key) : undefined);

  function submit(e: React.FormEvent) {
    e.preventDefault();
    onSubmit({
      answers: buildAnswers(form, values),
      attest: form.attestation !== null ? attest : undefined,
    });
  }

  return (
    <form className="form" onSubmit={submit}>
      <h3>{form.title}</h3>
      <ErrorBanner error={error instanceof ApiError && error.fields.length > 0 ? null : error} />
      {form.fields.map((field) => (
        <Field
          key={field.key}
          label={field.required ? field.label : `${field.label} (optional)`}
          error={fieldError(field.key)}
          hint={field.help || undefined}
        >
          {renderInput(field, values[field.key], (v) => set(field.key, v))}
        </Field>
      ))}
      {form.attestation !== null && (
        <label className="field check">
          <input type="checkbox" checked={attest} onChange={(e) => setAttest(e.target.checked)} required />
          <span>{form.attestation}</span>
        </label>
      )}
      {fieldError("attest") && <small className="error">{fieldError("attest")}</small>}
      <div className="form-actions">
        <button type="submit" disabled={busy || (form.attestation !== null && !attest)}>
          {busy ? "Submitting…" : "Submit form"}
        </button>
      </div>
    </form>
  );
}

/** One input for a form field. Money and integers are whole numbers; money is in cents, as the label says. */
function renderInput(field: FormField, value: FormValue | undefined, onChange: (v: FormValue) => void): ReactNode {
  const text = typeof value === "string" ? value : "";
  const required = field.required;
  switch (field.kind.type) {
    case "bool":
      return <input type="checkbox" checked={value === true} onChange={(e) => onChange(e.target.checked)} />;
    case "choice":
      return (
        <select value={text} required={required} onChange={(e) => onChange(e.target.value)}>
          <option value="">Choose…</option>
          {field.kind.options.map((o) => (
            <option key={o} value={o}>
              {humanize(o)}
            </option>
          ))}
        </select>
      );
    case "date":
      return <input type="date" value={text} required={required} onChange={(e) => onChange(e.target.value)} />;
    case "money":
    case "integer":
      return (
        <input
          type="number"
          inputMode="numeric"
          step={1}
          min={field.kind.type === "integer" ? undefined : 0}
          value={text}
          required={required}
          onChange={(e) => onChange(e.target.value)}
        />
      );
    default:
      return <input type="text" value={text} required={required} onChange={(e) => onChange(e.target.value)} />;
  }
}

/** Turns the typed values into the answers object. Empty optional fields are left out. */
function buildAnswers(form: FormDef, values: Record<string, FormValue>): Record<string, unknown> {
  const answers: Record<string, unknown> = {};
  for (const field of form.fields) {
    const v = values[field.key];
    if (field.kind.type === "bool") {
      answers[field.key] = v === true;
      continue;
    }
    if (typeof v !== "string" || v.trim() === "") continue;
    answers[field.key] = field.kind.type === "money" || field.kind.type === "integer" ? Number(v) : v.trim();
  }
  return answers;
}

/* ---------- an upload task ---------- */

const CONTENT_TYPES: Record<string, string> = {
  pdf: "application/pdf",
  png: "image/png",
  jpg: "image/jpeg",
  jpeg: "image/jpeg",
  heic: "image/heic",
};

/** Document category for an upload task, by its requirement key. */
function uploadCategory(key: string): DocumentCategory {
  if (key === "i9") return "i9";
  if (key === "w9" || key === "w4" || key === "g4") return "tax_form";
  if (key === "certificate_of_insurance") return "certificate_of_insurance";
  return "other";
}

function contentTypeFor(file: File): string | undefined {
  const ext = file.name.split(".").pop()?.toLowerCase() ?? "";
  return CONTENT_TYPES[ext];
}

/** Reads a file as standard base64, without the data-URL prefix. */
function readBase64(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => {
      const result = typeof reader.result === "string" ? reader.result : "";
      resolve(result.slice(result.indexOf(",") + 1));
    };
    reader.onerror = () => reject(reader.error ?? new Error("The file could not be read."));
    reader.readAsDataURL(file);
  });
}

function UploadPanel({
  task,
  workerId,
  completeAsync,
  busy,
  error,
}: {
  task: OnboardingTask;
  workerId: Uuid | undefined;
  completeAsync: CompleteAsync;
  busy: boolean;
  error: unknown;
}) {
  const qc = useQueryClient();
  const [file, setFile] = useState<File | null>(null);
  const [localError, setLocalError] = useState<string | null>(null);

  const upload = useMutation({
    mutationFn: async (f: File) => {
      if (workerId === undefined) throw new Error("Your worker record could not be found.");
      const contentType = contentTypeFor(f) ?? "application/octet-stream";
      const body: NewWorkerDocument = {
        worker_id: workerId,
        category: uploadCategory(task.key),
        title: task.title,
        filename: f.name,
        content_type: contentType,
        content_base64: await readBase64(f),
        expires_on: null,
        confidential: false,
      };
      const doc = await post<WorkerDocument>("/documents", body);
      await completeAsync(task.id, { document_id: doc.id });
    },
    onSuccess: () => qc.invalidateQueries({ queryKey: ["my-onboarding"] }),
  });

  function submit(e: React.FormEvent) {
    e.preventDefault();
    if (!file) return;
    if (!contentTypeFor(file)) {
      setLocalError("Upload a PDF, PNG, JPG or HEIC file.");
      return;
    }
    if (file.size > MAX_BYTES) {
      setLocalError("Files must be 10 MB or smaller.");
      return;
    }
    setLocalError(null);
    upload.mutate(file);
  }

  const working = upload.isPending || busy;

  return (
    <form className="form" onSubmit={submit}>
      <ErrorBanner error={localError ?? upload.error ?? error} />
      <Field label="File" hint="PDF, PNG, JPG or HEIC, up to 10 MB">
        <input
          type="file"
          accept=".pdf,.png,.jpg,.jpeg,.heic,application/pdf,image/png,image/jpeg,image/heic"
          onChange={(e) => setFile(e.target.files?.[0] ?? null)}
          required
        />
      </Field>
      <div className="form-actions">
        <button type="submit" disabled={working || file === null}>
          {working ? "Uploading…" : "Upload and submit"}
        </button>
      </div>
    </form>
  );
}

/* ---------- Tax ID (PATCH /workers/{id}/sensitive) ---------- */

function TaxIdCard({ worker }: { worker: Worker }) {
  const qc = useQueryClient();
  const [tin, setTin] = useState("");
  const [tinType, setTinType] = useState<TinType>("ssn");
  const [saved, setSaved] = useState<string | null>(null);

  const save = useMutation({
    mutationFn: (body: SensitiveTinPatch) => patch<Worker>(`/workers/${worker.id}/sensitive`, body),
    onMutate: () => setSaved(null),
    onSuccess: (w) => {
      setTin("");
      setSaved(w.tin_last4 ? `Saved. Ends in ${w.tin_last4}.` : "Saved.");
      qc.invalidateQueries({ queryKey: ["me-worker"] });
    },
  });

  function submit(e: React.FormEvent) {
    e.preventDefault();
    save.mutate({ tin: tin.replace(/[\s-]/g, ""), tin_type: tinType });
  }

  const tinError = save.error instanceof ApiError ? save.error.field("tin") : undefined;

  return (
    <section className="card portal-task">
      <div className="portal-task-head">
        <h2>Tax ID</h2>
        <StatusBadge
          status={worker.tin_last4 ? "ok" : "missing"}
          label={worker.tin_last4 ? "On file" : "Not on file"}
        />
      </div>
      {worker.tin_last4 && <p className="muted">Ends in {worker.tin_last4}. Enter a new number to replace it.</p>}
      <form className="form" onSubmit={submit}>
        <ErrorBanner error={save.error instanceof ApiError && save.error.fields.length > 0 ? null : save.error} />
        <Field label="Tax ID number" error={tinError}>
          <input
            type="text"
            inputMode="numeric"
            autoComplete="off"
            value={tin}
            onChange={(e) => setTin(e.target.value)}
            required
          />
        </Field>
        <Field label="Type">
          <select value={tinType} onChange={(e) => setTinType(e.target.value as TinType)}>
            <option value="ssn">Social Security number</option>
            <option value="ein">Employer ID number</option>
          </select>
        </Field>
        <div className="form-actions">
          <button type="submit" disabled={save.isPending || tin.trim() === ""}>
            {save.isPending ? "Saving…" : "Save Tax ID"}
          </button>
        </div>
        {saved && <Alert tone="success">{saved}</Alert>}
      </form>
    </section>
  );
}
