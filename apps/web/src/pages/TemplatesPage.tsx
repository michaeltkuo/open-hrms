/** Document templates: offer letters and contractor agreements, with merge-field insert and a sandboxed preview. Built by WP-215. */
import { useRef, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ApiError, get, patch, post } from "../lib/api";
import type { NewTemplate, Template, TemplateKind, TemplatePreview, UpdateTemplate } from "../lib/types";
import { Plus } from "lucide-react";
import { Alert, Button, Drawer, ErrorBanner, Field, PageHeader, StatusBadge, Table } from "../components/ui";

/** Merge fields a template body may use (crates/core/src/templates.rs MERGE_FIELDS). */
const MERGE_FIELDS = [
  "organization.name",
  "legal_employer.name",
  "legal_employer.address",
  "candidate.first_name",
  "candidate.last_name",
  "candidate.full_name",
  "candidate.email",
  "offer.worker_type",
  "offer.start_date",
  "offer.expires_on",
  "offer.roles",
  "offer.location",
  "offer.department",
  "offer.manager",
  "offer.pay_terms_html",
  "offer.custom_clauses_html",
  "today",
] as const;

const KINDS: { value: TemplateKind; label: string }[] = [
  { value: "offer_letter", label: "Offer letter" },
  { value: "contractor_agreement", label: "Contractor agreement" },
];

const kindLabel = (k: TemplateKind) => KINDS.find((x) => x.value === k)?.label ?? k;

interface Form {
  kind: TemplateKind;
  name: string;
  body: string;
  active: boolean;
}

const emptyForm: Form = { kind: "offer_letter", name: "", body: "", active: true };

const formFrom = (t: Template): Form => ({ kind: t.kind, name: t.name, body: t.body, active: t.active });

export function TemplatesPage() {
  const qc = useQueryClient();
  const list = useQuery({ queryKey: ["templates"], queryFn: () => get<Template[]>("/templates") });
  const [editing, setEditing] = useState<Template | null>(null);
  const [form, setForm] = useState<Form>(emptyForm);
  const [preview, setPreview] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [open, setOpen] = useState(false);
  const bodyRef = useRef<HTMLTextAreaElement>(null);

  const refresh = () => qc.invalidateQueries({ queryKey: ["templates"] });

  const startEdit = (t: Template) => {
    setEditing(t);
    setForm(formFrom(t));
    setPreview(null);
    setNotice(null);
    setOpen(true);
  };
  const startNew = () => {
    setEditing(null);
    setForm(emptyForm);
    setPreview(null);
    setNotice(null);
    setOpen(true);
  };
  const close = () => {
    setOpen(false);
    save.reset();
    previewMutation.reset();
  };

  const save = useMutation({
    mutationFn: () => {
      if (editing) {
        // Only the fields that differ from the saved template are sent.
        const body: UpdateTemplate = {};
        if (form.name !== editing.name) body.name = form.name;
        if (form.body !== editing.body) body.body = form.body;
        if (form.active !== editing.active) body.active = form.active;
        return Object.keys(body).length === 0 ? Promise.resolve(editing) : patch<Template>(`/templates/${editing.id}`, body);
      }
      const body: NewTemplate = { kind: form.kind, name: form.name, body: form.body };
      return post<Template>("/templates", body);
    },
    onSuccess: (saved) => {
      setNotice(editing ? "Template saved." : `Created "${saved.name}".`);
      setEditing(saved);
      setForm(formFrom(saved));
      setOpen(false);
      refresh();
    },
  });

  const install = useMutation({
    mutationFn: () => post<Template[]>("/templates/defaults", {}),
    onSuccess: (added) => {
      setNotice(added.length === 0 ? "The starter templates are already installed." : `Installed ${added.length} starter template(s).`);
      refresh();
    },
  });

  const previewMutation = useMutation({
    mutationFn: () => post<TemplatePreview>("/templates/preview", { body: form.body }),
    onSuccess: (res) => setPreview(res.html),
  });

  /** Inserts `{{ field }}` at the cursor, or at the end when the textarea has no focus. */
  const insertField = (field: string) => {
    const token = `{{ ${field} }}`;
    const el = bodyRef.current;
    const start = el?.selectionStart ?? form.body.length;
    const end = el?.selectionEnd ?? form.body.length;
    const next = form.body.slice(0, start) + token + form.body.slice(end);
    setForm({ ...form, body: next });
    requestAnimationFrame(() => {
      if (el) {
        el.focus();
        el.setSelectionRange(start + token.length, start + token.length);
      }
    });
  };

  const err = save.error instanceof ApiError ? save.error : null;
  const installError = install.error;

  return (
    <>
      <PageHeader
        title="Templates"
        description="Offer letters and contractor agreements with merge fields."
        action={
          <>
            <Button variant="secondary" onClick={() => install.mutate()} disabled={install.isPending}>
              Install starter templates
            </Button>
            <Button icon={Plus} onClick={startNew}>New template</Button>
          </>
        }
      />
      <ErrorBanner error={list.error ?? installError} />
      {notice && <Alert tone="success">{notice}</Alert>}
      <Table
        rows={list.data ?? []}
        empty="No templates yet. Install the starter templates or create one."
        columns={[
          { header: "Name", cell: (t) => t.name },
          { header: "Kind", cell: (t) => kindLabel(t.kind) },
          { header: "Status", cell: (t) => <StatusBadge status={t.active ? "active" : "inactive"} /> },
          {
            header: "",
            cell: (t) => (
              <div className="row-actions">
                <button className="link" onClick={() => startEdit(t)}>Edit</button>
              </div>
            ),
          },
        ]}
      />

      <Drawer wide open={open} onClose={close} title={editing ? `Edit ${editing.name}` : "New template"}>
      <form
        className="form"
        onSubmit={(e) => {
          e.preventDefault();
          setNotice(null);
          save.mutate();
        }}
      >
        {err && !err.fields.length && <ErrorBanner error={err} />}
        <div className="row">
          <Field label="Name" error={err?.field("name")}>
            <input value={form.name} onChange={(e) => setForm({ ...form, name: e.target.value })} />
          </Field>
          <Field label="Kind" error={err?.field("kind")}>
            <select
              value={form.kind}
              disabled={editing !== null}
              onChange={(e) => setForm({ ...form, kind: e.target.value as TemplateKind })}
            >
              {KINDS.map((k) => (
                <option key={k.value} value={k.value}>
                  {k.label}
                </option>
              ))}
            </select>
          </Field>
        </div>
        {editing && (
          <label className="field check">
            <input type="checkbox" checked={form.active} onChange={(e) => setForm({ ...form, active: e.target.checked })} />
            <span>Active</span>
          </label>
        )}
        <Field label="Body (Markdown with merge fields)" error={err?.field("body")}>
          <textarea ref={bodyRef} rows={14} value={form.body} onChange={(e) => setForm({ ...form, body: e.target.value })} />
        </Field>
        <fieldset className="checks">
          <legend>Merge fields (click to insert)</legend>
          {MERGE_FIELDS.map((f) => (
            <button key={f} type="button" className="link" onClick={() => insertField(f)}>
              {`{{ ${f} }}`}
            </button>
          ))}
        </fieldset>
        <div className="form-actions">
          <button type="submit" disabled={save.isPending}>
            {editing ? "Save changes" : "Create template"}
          </button>
          <Button variant="secondary" onClick={() => previewMutation.mutate()} disabled={previewMutation.isPending}>
            Preview
          </Button>
          <Button variant="ghost" onClick={close}>Cancel</Button>
        </div>
        {previewMutation.error && <ErrorBanner error={previewMutation.error} />}
        {preview !== null && (
          <iframe
            title="Template preview"
            sandbox=""
            srcDoc={preview}
            className="frame"
          />
        )}
      </form>
      </Drawer>
    </>
  );
}
