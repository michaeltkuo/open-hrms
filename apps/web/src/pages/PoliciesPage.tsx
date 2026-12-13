/** Policies: create and edit drafts, publish new versions, and see who has acknowledged the current version. Built by WP-215. */
import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ApiError, get, patch, post } from "../lib/api";
import type { NewPolicy, Policy, PolicyAcknowledgementStatus, UpdatePolicy, WorkerType } from "../lib/types";
import { Plus } from "lucide-react";
import { Alert, Button, Drawer, ErrorBanner, Field, PageHeader, Section, StatusBadge, Table } from "../components/ui";

const WORKER_TYPES: { value: WorkerType; label: string }[] = [
  { value: "employee", label: "Employees" },
  { value: "contractor", label: "Contractors" },
];

const typeLabel = (types: WorkerType[]) =>
  types.map((t) => WORKER_TYPES.find((x) => x.value === t)?.label ?? t).join(", ");

interface Form {
  title: string;
  body: string;
  workerTypes: WorkerType[];
  requiredAtOnboarding: boolean;
  requiresSignature: boolean;
}

const emptyForm: Form = { title: "", body: "", workerTypes: ["employee"], requiredAtOnboarding: false, requiresSignature: false };

const formFrom = (p: Policy): Form => ({
  title: p.title,
  body: p.body,
  workerTypes: p.worker_types,
  requiredAtOnboarding: p.required_at_onboarding,
  requiresSignature: p.requires_signature,
});

/** Only the fields that differ from the saved policy. */
function changedFields(orig: Policy, f: Form): UpdatePolicy {
  const body: UpdatePolicy = {};
  if (f.title !== orig.title) body.title = f.title;
  if (f.body !== orig.body) body.body = f.body;
  if (JSON.stringify([...f.workerTypes].sort()) !== JSON.stringify([...orig.worker_types].sort())) body.worker_types = f.workerTypes;
  if (f.requiredAtOnboarding !== orig.required_at_onboarding) body.required_at_onboarding = f.requiredAtOnboarding;
  if (f.requiresSignature !== orig.requires_signature) body.requires_signature = f.requiresSignature;
  return body;
}

export function PoliciesPage() {
  const qc = useQueryClient();
  const list = useQuery({ queryKey: ["policies"], queryFn: () => get<Policy[]>("/policies") });
  const [editing, setEditing] = useState<Policy | null>(null);
  const [form, setForm] = useState<Form>(emptyForm);
  const [notice, setNotice] = useState<string | null>(null);
  const [actionError, setActionError] = useState<unknown>(null);

  const acks = useQuery({
    queryKey: ["policy-acks", editing?.id],
    queryFn: () => get<PolicyAcknowledgementStatus[]>(`/policies/${editing?.id ?? ""}/acknowledgements`),
    enabled: editing !== null,
  });

  const [open, setOpen] = useState(false);

  const startEdit = (p: Policy) => {
    setEditing(p);
    setForm(formFrom(p));
    setNotice(null);
    setActionError(null);
    setOpen(true);
  };
  const startNew = () => {
    setEditing(null);
    setForm(emptyForm);
    setNotice(null);
    setActionError(null);
    setOpen(true);
  };
  const close = () => {
    setOpen(false);
    setEditing(null);
    setForm(emptyForm);
    setNotice(null);
    setActionError(null);
  };

  const refresh = () => qc.invalidateQueries({ queryKey: ["policies"] });

  const save = useMutation({
    mutationFn: () => {
      if (editing) {
        const body = changedFields(editing, form);
        return Object.keys(body).length === 0 ? Promise.resolve(editing) : patch<Policy>(`/policies/${editing.id}`, body);
      }
      const body: NewPolicy = {
        title: form.title,
        body: form.body,
        worker_types: form.workerTypes,
        required_at_onboarding: form.requiredAtOnboarding,
        requires_signature: form.requiresSignature,
      };
      return post<Policy>("/policies", body);
    },
    onSuccess: (saved) => {
      setActionError(null);
      setNotice("Draft saved. Publish it to make it visible to workers.");
      setEditing(saved);
      setForm(formFrom(saved));
      refresh();
    },
    onError: setActionError,
  });

  const publish = useMutation({
    mutationFn: (p: Policy) => post<Policy>(`/policies/${p.id}/publish`, {}),
    onSuccess: (p) => {
      setActionError(null);
      setNotice(`Published version ${p.version}. Workers must acknowledge it again.`);
      setEditing(p);
      setForm(formFrom(p));
      refresh();
      qc.invalidateQueries({ queryKey: ["policy-acks", p.id] });
    },
    onError: setActionError,
  });

  const doPublish = (p: Policy) => {
    if (!window.confirm(`Publish "${p.title}" as version ${p.version + 1}? Workers must acknowledge again.`)) return;
    setNotice(null);
    publish.mutate(p);
  };

  const toggleType = (t: WorkerType) =>
    setForm((f) => ({
      ...f,
      workerTypes: f.workerTypes.includes(t) ? f.workerTypes.filter((x) => x !== t) : [...f.workerTypes, t],
    }));

  const err = actionError instanceof ApiError ? actionError : null;
  const saving = save.isPending || publish.isPending;

  return (
    <>
      <PageHeader
        title="Policies"
        description="Handbook policies workers read and acknowledge."
        action={<Button icon={Plus} onClick={startNew}>New policy</Button>}
      />
      <ErrorBanner error={list.error} />
      <Table
        rows={list.data ?? []}
        empty="No policies yet."
        emptyAction={<Button variant="secondary" icon={Plus} onClick={startNew}>New policy</Button>}
        columns={[
          { header: "Title", cell: (p) => p.title },
          { header: "Version", cell: (p) => (p.version === 0 ? <span className="subtle">Unpublished</span> : `v${p.version}`) },
          { header: "Status", cell: (p) => <StatusBadge status={p.status} /> },
          { header: "Applies to", cell: (p) => typeLabel(p.worker_types) },
          { header: "Required at onboarding", cell: (p) => (p.required_at_onboarding ? "Yes" : <span className="subtle">No</span>) },
          { header: "Signature", cell: (p) => (p.requires_signature ? "Yes" : <span className="subtle">No</span>) },
          {
            header: "",
            cell: (p) => (
              <div className="row-actions">
                <button className="link" onClick={() => startEdit(p)}>Edit</button>
              </div>
            ),
          },
        ]}
      />

      <Drawer open={open} onClose={close} wide title={editing ? `Edit ${editing.title}` : "New policy"}>
        <div className="stack">
          <form
            className="form"
            onSubmit={(e) => {
              e.preventDefault();
              setNotice(null);
              setActionError(null);
              save.mutate();
            }}
          >
            {notice && <Alert tone="success">{notice}</Alert>}
            {actionError !== null && !err && <ErrorBanner error={actionError} />}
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
            <Field label="Title" error={err?.field("title")}>
              <input value={form.title} onChange={(e) => setForm({ ...form, title: e.target.value })} />
            </Field>
            <Field label="Body" error={err?.field("body")}>
              <textarea rows={12} value={form.body} onChange={(e) => setForm({ ...form, body: e.target.value })} />
            </Field>
            <fieldset className="checks">
              <legend>Applies to</legend>
              {WORKER_TYPES.map((t) => (
                <label key={t.value} className="field check">
                  <input type="checkbox" checked={form.workerTypes.includes(t.value)} onChange={() => toggleType(t.value)} />
                  <span>{t.label}</span>
                </label>
              ))}
              {err?.field("worker_types") && <small className="error">{err.field("worker_types")}</small>}
            </fieldset>
            <label className="field check">
              <input
                type="checkbox"
                checked={form.requiredAtOnboarding}
                onChange={(e) => setForm({ ...form, requiredAtOnboarding: e.target.checked })}
              />
              <span>Required at onboarding (adds an acknowledgement task to new checklists)</span>
            </label>
            <label className="field check">
              <input
                type="checkbox"
                checked={form.requiresSignature}
                onChange={(e) => setForm({ ...form, requiresSignature: e.target.checked })}
              />
              <span>Requires signature (workers type their legal name)</span>
            </label>
            <div className="form-actions">
              <button type="submit" disabled={saving}>
                {editing ? "Save changes" : "Create draft"}
              </button>
              {editing && (
                <Button variant="secondary" onClick={() => doPublish(editing)} disabled={saving}>
                  Publish version {editing.version + 1}
                </Button>
              )}
              <Button variant="ghost" onClick={close}>
                {editing ? "Close" : "Cancel"}
              </Button>
            </div>
          </form>

          {editing && (
            <Section
              title="Acknowledgements"
              description={
                editing.version === 0
                  ? "Publish the policy to start collecting acknowledgements."
                  : `Status for version ${editing.version}.`
              }
            >
              {acks.error && <ErrorBanner error={acks.error} />}
              <Table
                rows={acks.data ?? []}
                empty="No applicable workers."
                columns={[
                  { header: "Worker", cell: (a) => a.name },
                  {
                    header: "Acknowledged",
                    cell: (a) =>
                      a.acknowledged_at ? new Date(a.acknowledged_at).toLocaleString("en-US") : <StatusBadge status="pending" />,
                  },
                ]}
              />
            </Section>
          )}
        </div>
      </Drawer>
    </>
  );
}
