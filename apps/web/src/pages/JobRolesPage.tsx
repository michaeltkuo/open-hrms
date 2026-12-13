/** Job roles: kinds of work the organization offers. Create and edit (PATCH changed fields only). Pattern from EmployersPage. */
import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ApiError, get, patch, post } from "../lib/api";
import type { Cents, Eeo1Category, JobRole, NewJobRole, PayBasis, UpdateJobRole, WorkerEligibility } from "../lib/types";
import { Plus } from "lucide-react";
import { Button, Drawer, ErrorBanner, Field, PageHeader, StatusBadge, Table, humanize } from "../components/ui";

const PAY_BASES: PayBasis[] = ["hourly", "per_event", "per_shift", "daily", "salary", "project_fee"];
const ELIGIBILITY: WorkerEligibility[] = ["employees", "contractors", "both"];
const EEO1: Eeo1Category[] = [
  "executive_senior_officials",
  "first_mid_officials",
  "professionals",
  "technicians",
  "sales_workers",
  "administrative_support",
  "craft_workers",
  "operatives",
  "laborers_helpers",
  "service_workers",
];

const emptyForm = {
  name: "",
  description: "",
  default_pay_basis: "hourly" as PayBasis,
  default_rate: "",
  eligibility: "both" as WorkerEligibility,
  workers_comp_code: "",
  eeo1_category: "",
  flsa_exempt_eligible: false,
};
type Form = typeof emptyForm;

/** Dollars typed in the form to cents. Blank means no rate. */
const centsFrom = (dollars: string): Cents | null => (dollars.trim() === "" ? null : Math.round(parseFloat(dollars) * 100));

/** The form state for an existing job role. */
const formFrom = (r: JobRole): Form => ({
  name: r.name,
  description: r.description ?? "",
  default_pay_basis: r.default_pay_basis,
  default_rate: r.default_rate === null ? "" : (r.default_rate / 100).toFixed(2),
  eligibility: r.eligibility,
  workers_comp_code: r.workers_comp_code ?? "",
  eeo1_category: r.eeo1_category ?? "",
  flsa_exempt_eligible: r.flsa_exempt_eligible,
});

/** Only the fields that differ from the saved role. Cleared optional fields are sent as null. */
function changedFields(orig: JobRole, f: Form): UpdateJobRole {
  const body: UpdateJobRole = {};
  if (f.name !== orig.name) body.name = f.name;
  const description = f.description || null;
  if (description !== orig.description) body.description = description;
  if (f.default_pay_basis !== orig.default_pay_basis) body.default_pay_basis = f.default_pay_basis;
  const rate = centsFrom(f.default_rate);
  if (rate !== orig.default_rate) body.default_rate = rate;
  if (f.eligibility !== orig.eligibility) body.eligibility = f.eligibility;
  const comp = f.workers_comp_code || null;
  if (comp !== orig.workers_comp_code) body.workers_comp_code = comp;
  const eeo1 = (f.eeo1_category as Eeo1Category) || null;
  if (eeo1 !== orig.eeo1_category) body.eeo1_category = eeo1;
  if (f.flsa_exempt_eligible !== orig.flsa_exempt_eligible) body.flsa_exempt_eligible = f.flsa_exempt_eligible;
  return body;
}

export function JobRolesPage() {
  const qc = useQueryClient();
  const list = useQuery({
    queryKey: ["job-roles"],
    queryFn: () => get<JobRole[]>("/job-roles?include_inactive=true"),
  });
  const [form, setForm] = useState(emptyForm);
  const [editing, setEditing] = useState<JobRole | null>(null);
  const [open, setOpen] = useState(false);

  const cancelEdit = () => {
    setEditing(null);
    setForm(emptyForm);
    setOpen(false);
    create.reset();
    update.reset();
  };
  const startNew = () => {
    setEditing(null);
    setForm(emptyForm);
    setOpen(true);
  };
  const startEdit = (r: JobRole) => {
    setEditing(r);
    setForm(formFrom(r));
    setOpen(true);
  };

  const create = useMutation({
    mutationFn: () => {
      const body: NewJobRole = {
        name: form.name,
        description: form.description || null,
        default_pay_basis: form.default_pay_basis,
        default_rate: centsFrom(form.default_rate),
        eligibility: form.eligibility,
        workers_comp_code: form.workers_comp_code || null,
        eeo1_category: (form.eeo1_category as Eeo1Category) || null,
        flsa_exempt_eligible: form.flsa_exempt_eligible,
      };
      return post<JobRole>("/job-roles", body);
    },
    onSuccess: () => {
      cancelEdit();
      qc.invalidateQueries({ queryKey: ["job-roles"] });
    },
  });
  const update = useMutation({
    mutationFn: (orig: JobRole) => {
      const body = changedFields(orig, form);
      return Object.keys(body).length === 0 ? Promise.resolve(orig) : patch<JobRole>(`/job-roles/${orig.id}`, body);
    },
    onSuccess: () => {
      cancelEdit();
      qc.invalidateQueries({ queryKey: ["job-roles"] });
    },
  });
  const toggle = useMutation({
    mutationFn: (r: JobRole) => patch(`/job-roles/${r.id}`, { active: !r.active }),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["job-roles"] }),
  });

  const failure = editing ? update.error : create.error;
  const err = failure instanceof ApiError ? failure : null;

  return (
    <>
      <PageHeader
        title="Job roles"
        description="The kinds of work your organization offers."
        action={<Button icon={Plus} onClick={startNew}>Add job role</Button>}
      />
      <ErrorBanner error={list.error ?? toggle.error} />
      <Table
        rows={list.data ?? []}
        empty="No job roles yet. Add the kinds of work your organization offers."
        columns={[
          { header: "Name", cell: (r) => r.name },
          { header: "Pay basis", cell: (r) => humanize(r.default_pay_basis) },
          { header: "Default rate", align: "right", cell: (r) => (r.default_rate === null ? "—" : `$${(r.default_rate / 100).toFixed(2)}`) },
          { header: "Eligibility", cell: (r) => humanize(r.eligibility) },
          { header: "Status", cell: (r) => <StatusBadge status={r.active ? "active" : "inactive"} /> },
          {
            header: "",
            cell: (r) => (
              <div className="row-actions">
                <button className="link" onClick={() => startEdit(r)}>Edit</button>
                <button className="link" onClick={() => toggle.mutate(r)}>{r.active ? "Deactivate" : "Activate"}</button>
              </div>
            ),
          },
        ]}
      />

      <Drawer open={open} onClose={cancelEdit} title={editing ? `Edit ${editing.name}` : "Add job role"}>
      <form
        className="form"
        onSubmit={(e) => {
          e.preventDefault();
          if (editing) update.mutate(editing);
          else create.mutate();
        }}
      >
        {err && !err.fields.length && <ErrorBanner error={err} />}
        <Field label="Name" error={err?.field("name")}>
          <input value={form.name} onChange={(e) => setForm({ ...form, name: e.target.value })} />
        </Field>
        <Field label="Description (optional)" error={err?.field("description")}>
          <input value={form.description} onChange={(e) => setForm({ ...form, description: e.target.value })} />
        </Field>
        <div className="row">
          <Field label="Pay basis" error={err?.field("default_pay_basis")}>
            <select value={form.default_pay_basis} onChange={(e) => setForm({ ...form, default_pay_basis: e.target.value as PayBasis })}>
              {PAY_BASES.map((p) => <option key={p} value={p}>{humanize(p)}</option>)}
            </select>
          </Field>
          <Field
            label="Default rate in dollars (optional)"
            hint="Default only; a person's pay comes from their agreement."
            error={err?.field("default_rate")}
          >
            <input type="number" min="0" step="0.01" value={form.default_rate} onChange={(e) => setForm({ ...form, default_rate: e.target.value })} />
          </Field>
        </div>
        <div className="row">
          <Field label="Eligibility" error={err?.field("eligibility")}>
            <select value={form.eligibility} onChange={(e) => setForm({ ...form, eligibility: e.target.value as WorkerEligibility })}>
              {ELIGIBILITY.map((x) => <option key={x} value={x}>{humanize(x)}</option>)}
            </select>
          </Field>
          <Field label="Workers' comp code (optional)" error={err?.field("workers_comp_code")}>
            <input placeholder="8810" value={form.workers_comp_code} onChange={(e) => setForm({ ...form, workers_comp_code: e.target.value })} />
          </Field>
        </div>
        <Field label="EEO-1 category (optional)" error={err?.field("eeo1_category")}>
          <select value={form.eeo1_category} onChange={(e) => setForm({ ...form, eeo1_category: e.target.value })}>
            <option value="">None</option>
            {EEO1.map((c) => <option key={c} value={c}>{humanize(c)}</option>)}
          </select>
        </Field>
        <Field label="FLSA exempt eligible (salaried roles only)" className="check" error={err?.field("flsa_exempt_eligible")}>
          <input type="checkbox" checked={form.flsa_exempt_eligible} onChange={(e) => setForm({ ...form, flsa_exempt_eligible: e.target.checked })} />
        </Field>
        <div className="form-actions">
          <button type="submit" disabled={create.isPending || update.isPending}>
            {editing ? "Save changes" : "Add job role"}
          </button>
          <Button variant="secondary" onClick={cancelEdit}>Cancel</Button>
        </div>
      </form>
      </Drawer>
    </>
  );
}
