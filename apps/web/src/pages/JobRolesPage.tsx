/** Job roles: kinds of work the organization offers. Pattern from EmployersPage. */
import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ApiError, get, patch, post } from "../lib/api";
import type { Eeo1Category, JobRole, NewJobRole, PayBasis, WorkerEligibility } from "../lib/types";
import { ErrorBanner, Field, PageHeader, Table } from "../components/ui";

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

/** "per_event" -> "per event" for display. */
const words = (s: string) => s.replace(/_/g, " ");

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

export function JobRolesPage() {
  const qc = useQueryClient();
  const list = useQuery({
    queryKey: ["job-roles"],
    queryFn: () => get<JobRole[]>("/job-roles?include_inactive=true"),
  });
  const [form, setForm] = useState(emptyForm);

  const create = useMutation({
    mutationFn: () => {
      const body: NewJobRole = {
        name: form.name,
        description: form.description || null,
        default_pay_basis: form.default_pay_basis,
        default_rate: form.default_rate.trim() === "" ? null : Math.round(parseFloat(form.default_rate) * 100),
        eligibility: form.eligibility,
        workers_comp_code: form.workers_comp_code || null,
        eeo1_category: (form.eeo1_category as Eeo1Category) || null,
        flsa_exempt_eligible: form.flsa_exempt_eligible,
      };
      return post<JobRole>("/job-roles", body);
    },
    onSuccess: () => {
      setForm(emptyForm);
      qc.invalidateQueries({ queryKey: ["job-roles"] });
    },
  });
  const toggle = useMutation({
    mutationFn: (r: JobRole) => patch(`/job-roles/${r.id}`, { active: !r.active }),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["job-roles"] }),
  });

  const err = create.error instanceof ApiError ? create.error : null;

  return (
    <>
      <PageHeader title="Job roles" />
      <ErrorBanner error={list.error ?? toggle.error} />
      <Table
        rows={list.data ?? []}
        empty="No job roles yet. Add the kinds of work your organization offers below."
        columns={[
          { header: "Name", cell: (r) => r.name },
          { header: "Pay basis", cell: (r) => words(r.default_pay_basis) },
          { header: "Default rate", cell: (r) => (r.default_rate === null ? "—" : `$${(r.default_rate / 100).toFixed(2)}`) },
          { header: "Eligibility", cell: (r) => words(r.eligibility) },
          { header: "Status", cell: (r) => (r.active ? "Active" : "Inactive") },
          { header: "", cell: (r) => <button className="link" onClick={() => toggle.mutate(r)}>{r.active ? "Deactivate" : "Activate"}</button> },
        ]}
      />

      <form className="card form" onSubmit={(e) => { e.preventDefault(); create.mutate(); }}>
        <h2>Add job role</h2>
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
              {PAY_BASES.map((p) => <option key={p} value={p}>{words(p)}</option>)}
            </select>
          </Field>
          <Field label="Default rate in dollars (optional)" error={err?.field("default_rate")}>
            <input type="number" min="0" step="0.01" value={form.default_rate} onChange={(e) => setForm({ ...form, default_rate: e.target.value })} />
          </Field>
        </div>
        <div className="row">
          <Field label="Eligibility" error={err?.field("eligibility")}>
            <select value={form.eligibility} onChange={(e) => setForm({ ...form, eligibility: e.target.value as WorkerEligibility })}>
              {ELIGIBILITY.map((x) => <option key={x} value={x}>{words(x)}</option>)}
            </select>
          </Field>
          <Field label="Workers' comp code (optional)" error={err?.field("workers_comp_code")}>
            <input placeholder="8810" value={form.workers_comp_code} onChange={(e) => setForm({ ...form, workers_comp_code: e.target.value })} />
          </Field>
        </div>
        <Field label="EEO-1 category (optional)" error={err?.field("eeo1_category")}>
          <select value={form.eeo1_category} onChange={(e) => setForm({ ...form, eeo1_category: e.target.value })}>
            <option value="">None</option>
            {EEO1.map((c) => <option key={c} value={c}>{words(c)}</option>)}
          </select>
        </Field>
        <Field label="FLSA exempt eligible (salaried roles only)" error={err?.field("flsa_exempt_eligible")}>
          <input type="checkbox" checked={form.flsa_exempt_eligible} onChange={(e) => setForm({ ...form, flsa_exempt_eligible: e.target.checked })} />
        </Field>
        <button type="submit" disabled={create.isPending}>Add job role</button>
      </form>
    </>
  );
}
