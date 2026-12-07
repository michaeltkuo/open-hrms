/** Onboarding checklist on the worker page: tasks, the generic form renderer for employer forms, waive, add task, start. Built by WP-215. */
import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ApiError, get, post } from "../lib/api";
import type {
  CompleteOnboardingTask,
  NewOnboardingChecklist,
  NewOnboardingTask,
  OnboardingAssignee,
  OnboardingChecklist,
  OnboardingFormDef,
  OnboardingFormField,
  OnboardingTask,
} from "../lib/types";
import { Field, Table } from "./ui";

const ASSIGNEES: { value: OnboardingAssignee; label: string }[] = [
  { value: "worker", label: "Worker" },
  { value: "employer", label: "Employer" },
];

const KIND_LABELS: Record<OnboardingTask["kind"], string> = {
  form: "Form",
  upload: "Upload",
  acknowledgement: "Policy",
  employer: "Employer step",
  custom: "Custom",
};

/** Today's date as "YYYY-MM-DD" in the user's local time. */
const today = () => {
  const d = new Date();
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
};

/** A task is overdue when it is still open and its due date has passed. */
const isOverdue = (t: OnboardingTask, todayStr: string) => t.status === "open" && t.due_date !== null && t.due_date < todayStr;

/** Initial answer state for a form: bools start false so they are always sent; everything else starts empty. */
function initialAnswers(def: OnboardingFormDef): Record<string, string | boolean> {
  const out: Record<string, string | boolean> = {};
  for (const f of def.fields) {
    if (f.kind.type === "bool") out[f.key] = false;
    else out[f.key] = "";
  }
  return out;
}

/** Turns the typed answers into the JSON the server validates. Blank values are left out (null counts as absent). */
function toAnswers(def: OnboardingFormDef, values: Record<string, string | boolean>): Record<string, unknown> {
  const out: Record<string, unknown> = {};
  for (const f of def.fields) {
    const v = values[f.key];
    if (f.kind.type === "bool") {
      out[f.key] = v === true;
      continue;
    }
    if (typeof v !== "string" || v.trim() === "") continue;
    if (f.kind.type === "money" || f.kind.type === "integer") {
      // Money fields are whole cents; the label says so.
      out[f.key] = Math.round(Number(v));
    } else {
      out[f.key] = v;
    }
  }
  return out;
}

/** One form question rendered for its kind. Money and integer fields are whole numbers. */
function FormInput({
  field,
  value,
  onChange,
  error,
}: {
  field: OnboardingFormField;
  value: string | boolean;
  onChange: (v: string | boolean) => void;
  error?: string;
}) {
  const label = field.required ? `${field.label} *` : field.label;
  const kind = field.kind;
  if (kind.type === "bool") {
    return (
      <label className="field check">
        <input type="checkbox" checked={value === true} onChange={(e) => onChange(e.target.checked)} />
        <span>{label}</span>
        {field.help && <small className="muted">{field.help}</small>}
        {error && <small className="error">{error}</small>}
      </label>
    );
  }
  if (kind.type === "choice") {
    return (
      <Field label={label} error={error}>
        <select value={typeof value === "string" ? value : ""} onChange={(e) => onChange(e.target.value)}>
          <option value="">—</option>
          {kind.options.map((o) => (
            <option key={o} value={o}>
              {o}
            </option>
          ))}
        </select>
        {field.help && <small className="muted">{field.help}</small>}
      </Field>
    );
  }
  if (kind.type === "ssn") {
    // The tax ID is never collected on a form; the portal asks for it separately.
    return <p className="muted">{label}: collected through the worker portal, not here.</p>;
  }
  const inputType = kind.type === "date" ? "date" : kind.type === "money" || kind.type === "integer" ? "number" : "text";
  return (
    <Field label={label} error={error}>
      <input
        type={inputType}
        step={kind.type === "money" || kind.type === "integer" ? 1 : undefined}
        value={typeof value === "string" ? value : ""}
        onChange={(e) => onChange(e.target.value)}
      />
      {field.help && <small className="muted">{field.help}</small>}
    </Field>
  );
}

/** The "Complete" form for one employer task, rendered from its form definition. */
function CompleteForm({
  task,
  def,
  onDone,
  onCancel,
}: {
  task: OnboardingTask;
  def: OnboardingFormDef;
  onDone: () => void;
  onCancel: () => void;
}) {
  const qc = useQueryClient();
  const [values, setValues] = useState(() => initialAnswers(def));
  const [attested, setAttested] = useState(false);
  const complete = useMutation({
    mutationFn: () => {
      const body: CompleteOnboardingTask = { answers: toAnswers(def, values) };
      if (def.attestation) body.attest = attested;
      return post<OnboardingTask>(`/onboarding-tasks/${task.id}/complete`, body);
    },
    onSuccess: () => {
      qc.invalidateQueries({ queryKey: ["onboarding-checklist"] });
      onDone();
    },
  });
  const err = complete.error instanceof ApiError ? complete.error : null;
  const fieldError = (key: string) => err?.field(key) ?? err?.field(`answers.${key}`);

  return (
    <form
      className="card form"
      onSubmit={(e) => {
        e.preventDefault();
        complete.mutate();
      }}
    >
      <h3>{def.title}</h3>
      {err && !err.fields.length && <div className="banner error">{err.message}</div>}
      {err && err.fields.length > 0 && (
        <ul className="error">
          {err.fields.map((f) => (
            <li key={`${f.field}-${f.message}`}>
              {f.field}: {f.message}
            </li>
          ))}
        </ul>
      )}
      {def.fields.map((f) => (
        <FormInput
          key={f.key}
          field={f}
          value={values[f.key]}
          error={fieldError(f.key)}
          onChange={(v) => setValues({ ...values, [f.key]: v })}
        />
      ))}
      {def.attestation && (
        <label className="field check">
          <input type="checkbox" checked={attested} onChange={(e) => setAttested(e.target.checked)} />
          <span>{def.attestation}</span>
        </label>
      )}
      <div className="row-actions">
        <button type="submit" disabled={complete.isPending}>
          Mark complete
        </button>
        <button type="button" className="link" onClick={onCancel}>
          Cancel
        </button>
      </div>
    </form>
  );
}

/** Shows the saved answers of a completed form (HR only). */
function AnswersView({ taskId }: { taskId: string }) {
  const answers = useQuery({
    queryKey: ["onboarding-answers", taskId],
    queryFn: () => get<Record<string, unknown>>(`/onboarding-tasks/${taskId}/answers`),
  });
  if (answers.error) return <p className="error">{String(answers.error)}</p>;
  if (!answers.data) return <p className="muted">Loading answers…</p>;
  return <pre className="answers">{JSON.stringify(answers.data, null, 2)}</pre>;
}

export function OnboardingPanel({ workerId }: { workerId: string }) {
  const qc = useQueryClient();
  const checklistQuery = useQuery({
    queryKey: ["onboarding-checklist", workerId],
    queryFn: async () => {
      try {
        return await get<OnboardingChecklist>(`/workers/${workerId}/onboarding`);
      } catch (e) {
        // 404 means no checklist has been started for this worker yet.
        if (e instanceof ApiError && e.status === 404) return null;
        throw e;
      }
    },
  });
  const forms = useQuery({ queryKey: ["onboarding-forms"], queryFn: () => get<OnboardingFormDef[]>("/forms"), staleTime: Infinity });

  const [startDate, setStartDate] = useState(today());
  const [completing, setCompleting] = useState<string | null>(null);
  const [answersFor, setAnswersFor] = useState<string | null>(null);
  const [newTask, setNewTask] = useState<NewOnboardingTask>({ title: "", assignee: "employer", due_date: null, required: true });
  const [notice, setNotice] = useState<string | null>(null);
  const [actionError, setActionError] = useState<unknown>(null);

  const refresh = () => {
    qc.invalidateQueries({ queryKey: ["onboarding-checklist", workerId] });
    qc.invalidateQueries({ queryKey: ["onboarding"] });
  };

  const start = useMutation({
    mutationFn: () => {
      const body: NewOnboardingChecklist = { start_date: startDate };
      return post<OnboardingChecklist>(`/workers/${workerId}/onboarding`, body);
    },
    onSuccess: () => {
      setNotice("Onboarding started.");
      refresh();
    },
    onError: setActionError,
  });

  const waive = useMutation({
    mutationFn: ({ task, note }: { task: OnboardingTask; note: string }) =>
      post<OnboardingTask>(`/onboarding-tasks/${task.id}/waive`, { note }),
    onSuccess: refresh,
    onError: setActionError,
  });

  const addTask = useMutation({
    mutationFn: (checklistId: string) => {
      const body: NewOnboardingTask = {
        title: newTask.title.trim(),
        assignee: newTask.assignee,
        due_date: newTask.due_date || null,
        required: newTask.required ?? true,
      };
      return post<OnboardingTask>(`/onboarding/${checklistId}/tasks`, body);
    },
    onSuccess: () => {
      setNewTask({ title: "", assignee: "employer", due_date: null, required: true });
      setNotice("Task added.");
      refresh();
    },
    onError: setActionError,
  });

  const doWaive = (task: OnboardingTask) => {
    const note = window.prompt(`Why is "${task.title}" being waived? A note is required.`);
    if (note === null) return;
    if (note.trim() === "") {
      setActionError(new Error("A note is required to waive a task."));
      return;
    }
    setNotice(null);
    waive.mutate({ task, note: note.trim() });
  };

  if (checklistQuery.isPending) return <div className="card"><h2>Onboarding</h2><p className="muted">Loading…</p></div>;
  if (checklistQuery.error) return <div className="card"><h2>Onboarding</h2><div className="banner error">{String(checklistQuery.error)}</div></div>;

  const checklist = checklistQuery.data ?? null;
  const todayStr = today();
  const formDefs = forms.data ?? [];
  const formFor = (key: string | null) => formDefs.find((f) => f.key === key) ?? null;
  const err = actionError instanceof ApiError ? actionError : null;

  if (!checklist) {
    return (
      <div className="card">
        <h2>Onboarding</h2>
        <p className="muted">No onboarding checklist yet.</p>
        {notice && <div className="banner notice">{notice}</div>}
        {actionError !== null && <div className="banner error">{actionError instanceof Error ? actionError.message : String(actionError)}</div>}
        <form
          className="form"
          onSubmit={(e) => {
            e.preventDefault();
            setActionError(null);
            start.mutate();
          }}
        >
          <Field label="Start date">
            <input type="date" value={startDate} onChange={(e) => setStartDate(e.target.value)} />
          </Field>
          <button type="submit" disabled={start.isPending || startDate === ""}>
            Start onboarding
          </button>
        </form>
      </div>
    );
  }

  const tasks = checklist.tasks;
  const completingTask = completing ? tasks.find((t) => t.id === completing) ?? null : null;
  const completingDef = completingTask ? formFor(completingTask.form_key) : null;

  return (
    <div className="card">
      <h2>Onboarding</h2>
      <p>
        Status: <strong>{checklist.status}</strong>, start {checklist.start_date}, rules for {checklist.state}.
      </p>
      {notice && <div className="banner notice">{notice}</div>}
      {actionError !== null && (
        <div className="banner error">
          {err ? err.message : actionError instanceof Error ? actionError.message : String(actionError)}
        </div>
      )}
      <Table
        rows={tasks}
        empty="No tasks on this checklist."
        columns={[
          { header: "Task", cell: (t) => t.title },
          { header: "Kind", cell: (t) => KIND_LABELS[t.kind] },
          { header: "Assignee", cell: (t) => (t.assignee === "employer" ? "Employer" : "Worker") },
          {
            header: "Due",
            cell: (t) =>
              t.due_date ? (
                <span style={isOverdue(t, todayStr) ? { color: "var(--danger, #b42318)", fontWeight: 600 } : undefined}>
                  {t.due_date}
                  {isOverdue(t, todayStr) ? " (overdue)" : ""}
                </span>
              ) : (
                "—"
              ),
          },
          { header: "Status", cell: (t) => (t.note ? `${t.status} — ${t.note}` : t.status) },
          {
            header: "",
            cell: (t) => (
              <span className="row-actions">
                {t.status === "open" && t.assignee === "employer" && formFor(t.form_key) && (
                  <button className="link" onClick={() => setCompleting(t.id)}>
                    Complete
                  </button>
                )}
                {t.status === "open" && (
                  <button className="link" onClick={() => doWaive(t)} disabled={waive.isPending}>
                    Waive
                  </button>
                )}
                {t.form_key && (
                  <button className="link" onClick={() => setAnswersFor(answersFor === t.id ? null : t.id)}>
                    {answersFor === t.id ? "Hide answers" : "View answers"}
                  </button>
                )}
              </span>
            ),
          },
        ]}
      />
      {answersFor && <AnswersView taskId={answersFor} />}
      {completingTask && completingDef && (
        <CompleteForm task={completingTask} def={completingDef} onDone={() => setCompleting(null)} onCancel={() => setCompleting(null)} />
      )}

      {checklist.status === "open" && (
        <form
          className="form"
          onSubmit={(e) => {
            e.preventDefault();
            setNotice(null);
            setActionError(null);
            addTask.mutate(checklist.id);
          }}
        >
          <h3>Add task</h3>
          <div className="row">
            <Field label="Title">
              <input value={newTask.title} onChange={(e) => setNewTask({ ...newTask, title: e.target.value })} />
            </Field>
            <Field label="Assignee">
              <select value={newTask.assignee} onChange={(e) => setNewTask({ ...newTask, assignee: e.target.value as OnboardingAssignee })}>
                {ASSIGNEES.map((a) => (
                  <option key={a.value} value={a.value}>
                    {a.label}
                  </option>
                ))}
              </select>
            </Field>
            <Field label="Due date">
              <input type="date" value={newTask.due_date ?? ""} onChange={(e) => setNewTask({ ...newTask, due_date: e.target.value || null })} />
            </Field>
          </div>
          <label className="field check">
            <input type="checkbox" checked={newTask.required ?? true} onChange={(e) => setNewTask({ ...newTask, required: e.target.checked })} />
            <span>Required before the checklist completes</span>
          </label>
          <button type="submit" disabled={addTask.isPending || newTask.title.trim() === ""}>
            Add task
          </button>
        </form>
      )}
    </div>
  );
}
