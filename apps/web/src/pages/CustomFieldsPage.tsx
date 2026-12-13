/** Custom fields: definitions grouped by the record type they extend. Pattern from EmployersPage. */
import { useMemo, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ApiError, get, patch, post } from "../lib/api";
import type { CustomEntity, CustomFieldDef, FieldType, NewCustomFieldDef } from "../lib/types";
import { Plus } from "lucide-react";
import { Button, Drawer, ErrorBanner, Field, PageHeader, Section, StatusBadge, Table, humanize } from "../components/ui";

const ENTITIES: CustomEntity[] = ["worker", "event", "shift", "agreement"];
const FIELD_TYPES: FieldType[] = ["text", "number", "date", "select", "link", "boolean"];

const emptyForm = {
  entity: "worker" as CustomEntity,
  key: "",
  label: "",
  field_type: "text" as FieldType,
  options: "",
  required: false,
  help_text: "",
};

export function CustomFieldsPage() {
  const qc = useQueryClient();
  const list = useQuery({
    queryKey: ["custom-fields"],
    queryFn: () => get<CustomFieldDef[]>("/custom-fields?include_inactive=true"),
  });
  const [form, setForm] = useState(emptyForm);
  const [open, setOpen] = useState(false);
  const close = () => {
    setForm(emptyForm);
    setOpen(false);
    create.reset();
  };

  const groups = useMemo(() => {
    const all = list.data ?? [];
    return ENTITIES.map((e) => ({ entity: e, fields: all.filter((f) => f.entity === e) }));
  }, [list.data]);

  const create = useMutation({
    mutationFn: () => {
      const isSelect = form.field_type === "select";
      const body: NewCustomFieldDef = {
        entity: form.entity,
        key: form.key,
        label: form.label,
        field_type: form.field_type,
        options: isSelect ? form.options.split(",").map((o) => o.trim()).filter((o) => o !== "") : null,
        required: form.required,
        help_text: form.help_text || null,
      };
      return post<CustomFieldDef>("/custom-fields", body);
    },
    onSuccess: () => {
      close();
      qc.invalidateQueries({ queryKey: ["custom-fields"] });
    },
  });
  const toggle = useMutation({
    mutationFn: (f: CustomFieldDef) => patch(`/custom-fields/${f.id}`, { active: !f.active }),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["custom-fields"] }),
  });

  const err = create.error instanceof ApiError ? create.error : null;

  return (
    <>
      <PageHeader
        title="Custom fields"
        description="Extra fields on workers, events, shifts and agreements."
        action={<Button icon={Plus} onClick={() => setOpen(true)}>Add custom field</Button>}
      />
      <ErrorBanner error={list.error ?? toggle.error} />
      <div className="stack">
      {groups.map((g) => (
        <Section key={g.entity} title={humanize(g.entity)}>
          <Table
            rows={g.fields}
            empty={`No custom fields for ${g.entity}s yet.`}
            columns={[
              { header: "Label", cell: (f) => f.label },
              { header: "Key", cell: (f) => <code>{f.key}</code> },
              { header: "Type", cell: (f) => (f.field_type === "select" ? `Select (${f.options.join(", ")})` : humanize(f.field_type)) },
              { header: "Required", cell: (f) => (f.required ? "Yes" : "No") },
              { header: "Status", cell: (f) => <StatusBadge status={f.active ? "active" : "inactive"} /> },
              {
                header: "",
                cell: (f) => (
                  <div className="row-actions">
                    <button className="link" onClick={() => toggle.mutate(f)}>{f.active ? "Deactivate" : "Activate"}</button>
                  </div>
                ),
              },
            ]}
          />
        </Section>
      ))}
      </div>

      <Drawer open={open} onClose={close} title="Add custom field">
      <form className="form" onSubmit={(e) => { e.preventDefault(); create.mutate(); }}>
        {err && !err.fields.length && <ErrorBanner error={err} />}
        <div className="row">
          <Field label="Applies to" error={err?.field("entity")}>
            <select value={form.entity} onChange={(e) => setForm({ ...form, entity: e.target.value as CustomEntity })}>
              {ENTITIES.map((en) => <option key={en} value={en}>{humanize(en)}</option>)}
            </select>
          </Field>
          <Field label="Type" error={err?.field("field_type")}>
            <select value={form.field_type} onChange={(e) => setForm({ ...form, field_type: e.target.value as FieldType })}>
              {FIELD_TYPES.map((t) => <option key={t} value={t}>{humanize(t)}</option>)}
            </select>
          </Field>
        </div>
        <div className="row">
          <Field label="Label" error={err?.field("label")}>
            <input value={form.label} onChange={(e) => setForm({ ...form, label: e.target.value })} />
          </Field>
          <Field label="Key" hint="Lowercase letters, digits and _." error={err?.field("key")}>
            <input placeholder="shirt_size" value={form.key} onChange={(e) => setForm({ ...form, key: e.target.value })} />
          </Field>
        </div>
        {form.field_type === "select" && (
          <Field label="Options (comma-separated)" error={err?.field("options")}>
            <input placeholder="S, M, L, XL" value={form.options} onChange={(e) => setForm({ ...form, options: e.target.value })} />
          </Field>
        )}
        <Field label="Help text (optional)" error={err?.field("help_text")}>
          <input value={form.help_text} onChange={(e) => setForm({ ...form, help_text: e.target.value })} />
        </Field>
        <Field label="Required" className="check" error={err?.field("required")}>
          <input type="checkbox" checked={form.required} onChange={(e) => setForm({ ...form, required: e.target.checked })} />
        </Field>
        <div className="form-actions">
          <button type="submit" disabled={create.isPending}>Add custom field</button>
          <Button variant="secondary" onClick={close}>Cancel</Button>
        </div>
      </form>
      </Drawer>
    </>
  );
}
