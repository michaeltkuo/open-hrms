/** Departments: a tree by parent, with a create form. Pattern from EmployersPage. */
import { useMemo, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ApiError, get, patch, post } from "../lib/api";
import type { Department, NewDepartment } from "../lib/types";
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

export function DepartmentsPage() {
  const qc = useQueryClient();
  const list = useQuery({
    queryKey: ["departments"],
    queryFn: () => get<Department[]>("/departments?include_inactive=true"),
  });
  const [form, setForm] = useState(emptyForm);
  const rows = useMemo(() => flattenTree(list.data ?? []), [list.data]);
  const nameOf = (id: string | null) => list.data?.find((d) => d.id === id)?.name ?? "—";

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
  const toggle = useMutation({
    mutationFn: (d: Department) => patch(`/departments/${d.id}`, { active: !d.active }),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["departments"] }),
  });

  const err = create.error instanceof ApiError ? create.error : null;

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
          { header: "", cell: (r) => <button className="link" onClick={() => toggle.mutate(r.dept)}>{r.dept.active ? "Deactivate" : "Activate"}</button> },
        ]}
      />

      <form className="card form" onSubmit={(e) => { e.preventDefault(); create.mutate(); }}>
        <h2>Add department</h2>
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
              {(list.data ?? []).map((d) => <option key={d.id} value={d.id}>{d.name}</option>)}
            </select>
          </Field>
        </div>
        <button type="submit" disabled={create.isPending}>Add department</button>
      </form>
    </>
  );
}
