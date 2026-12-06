/** Departments: a tree by parent, with create and edit forms. Pattern from EmployersPage. */
import { useMemo, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ApiError, get, patch, post } from "../lib/api";
import type { Department, NewDepartment, UpdateDepartment } from "../lib/types";
import { ErrorBanner, Field, PageHeader, Table } from "../components/ui";

type Row = { dept: Department; depth: number };

/** Orders departments depth-first by name, indenting children under their parent.
 * A department whose parent is missing from the list is shown at the top level. */
function flattenTree(depts: Department[]): Row[] {
  const ids = new Set(depts.map((d) => d.id));
  const children = new Map<string | null, Department[]>();
  for (const d of depts) {
    const key = d.parent_id && ids.has(d.parent_id) ? d.parent_id : null;
    children.set(key, [...(children.get(key) ?? []), d]);
  }
  const out: Row[] = [];
  const walk = (parent: string | null, depth: number) => {
    const kids = (children.get(parent) ?? []).sort((a, b) => a.name.localeCompare(b.name));
    for (const dept of kids) {
      out.push({ dept, depth });
      walk(dept.id, depth + 1);
    }
  };
  walk(null, 0);
  return out;
}

const emptyForm = { name: "", code: "", parent_id: "" };
type Form = typeof emptyForm;

/** The form state for an existing department. */
const formFrom = (d: Department): Form => ({ name: d.name, code: d.code ?? "", parent_id: d.parent_id ?? "" });

/** Only the fields that differ from the saved department. Cleared code or parent is sent as null. */
function changedFields(orig: Department, f: Form): UpdateDepartment {
  const body: UpdateDepartment = {};
  if (f.name !== orig.name) body.name = f.name;
  const code = f.code.trim() === "" ? null : f.code;
  if (code !== orig.code) body.code = code;
  const parent = f.parent_id === "" ? null : f.parent_id;
  if (parent !== orig.parent_id) body.parent_id = parent;
  return body;
}

export function DepartmentsPage() {
  const qc = useQueryClient();
  const list = useQuery({
    queryKey: ["departments"],
    queryFn: () => get<Department[]>("/departments?include_inactive=true"),
  });
  const [form, setForm] = useState<Form>(emptyForm);
  const [editing, setEditing] = useState<Department | null>(null);
  const rows = useMemo(() => flattenTree(list.data ?? []), [list.data]);
  const nameOf = (id: string | null) => list.data?.find((d) => d.id === id)?.name ?? "—";

  const cancelEdit = () => {
    setEditing(null);
    setForm(emptyForm);
  };
  const startEdit = (d: Department) => {
    setEditing(d);
    setForm(formFrom(d));
  };

  const create = useMutation({
    mutationFn: () => {
      const body: NewDepartment = {
        name: form.name,
        code: form.code || null,
        parent_id: form.parent_id || null,
      };
      return post<Department>("/departments", body);
    },
    onSuccess: () => {
      setForm(emptyForm);
      qc.invalidateQueries({ queryKey: ["departments"] });
    },
  });
  const update = useMutation({
    mutationFn: (orig: Department) => {
      const body = changedFields(orig, form);
      return Object.keys(body).length === 0 ? Promise.resolve(orig) : patch<Department>(`/departments/${orig.id}`, body);
    },
    onSuccess: () => {
      cancelEdit();
      qc.invalidateQueries({ queryKey: ["departments"] });
    },
  });
  const toggle = useMutation({
    mutationFn: (d: Department) => patch(`/departments/${d.id}`, { active: !d.active }),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["departments"] }),
  });

  const failure = editing ? update.error : create.error;
  const err = failure instanceof ApiError ? failure : null;
  // A department cannot be its own parent (the server also rejects cycles).
  const parentChoices = (list.data ?? []).filter((d) => d.id !== editing?.id);

  return (
    <>
      <PageHeader title="Departments" />
      <ErrorBanner error={list.error ?? toggle.error} />
      <Table
        rows={rows}
        empty="No departments yet. Add a team or unit below."
        columns={[
          { header: "Name", cell: (r) => <span style={{ paddingLeft: r.depth * 20 }}>{r.depth > 0 && "↳ "}{r.dept.name}</span> },
          { header: "Code", cell: (r) => r.dept.code ?? "—" },
          { header: "Parent", cell: (r) => nameOf(r.dept.parent_id) },
          { header: "Status", cell: (r) => (r.dept.active ? "Active" : "Inactive") },
          {
            header: "",
            cell: (r) => (
              <>
                <button className="link" onClick={() => startEdit(r.dept)}>Edit</button>{" "}
                <button className="link" onClick={() => toggle.mutate(r.dept)}>{r.dept.active ? "Deactivate" : "Activate"}</button>
              </>
            ),
          },
        ]}
      />

      <form
        className="card form"
        onSubmit={(e) => {
          e.preventDefault();
          if (editing) update.mutate(editing);
          else create.mutate();
        }}
      >
        <h2>{editing ? `Edit ${editing.name}` : "Add department"}</h2>
        {err && !err.fields.length && <ErrorBanner error={err} />}
        <Field label="Name" error={err?.field("name")}>
          <input value={form.name} onChange={(e) => setForm({ ...form, name: e.target.value })} />
        </Field>
        <div className="row">
          <Field label="Code (optional)" error={err?.field("code")}>
            <input placeholder="OPS" value={form.code} onChange={(e) => setForm({ ...form, code: e.target.value })} />
          </Field>
          <Field label="Parent department" error={err?.field("parent_id")}>
            <select value={form.parent_id} onChange={(e) => setForm({ ...form, parent_id: e.target.value })}>
              <option value="">None (top level)</option>
              {parentChoices.map((d) => <option key={d.id} value={d.id}>{d.name}</option>)}
            </select>
          </Field>
        </div>
        <button type="submit" disabled={create.isPending || update.isPending}>
          {editing ? "Save changes" : "Add department"}
        </button>
        {editing && <button type="button" className="link" onClick={cancelEdit}>Cancel</button>}
      </form>
    </>
  );
}
