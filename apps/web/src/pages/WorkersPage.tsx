/** Workers: filtered list and an add-worker form. Pattern from EmployersPage. */
import { useState } from "react";
import { Link } from "react-router-dom";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ApiError, get, post } from "../lib/api";
import type {
  ContractorEntity,
  FlsaStatus,
  LegalEmployer,
  NewWorker,
  Worker,
  WorkerStatus,
  WorkerType,
  WorkLocation,
} from "../lib/types";
import { Plus } from "lucide-react";
import { Avatar, Button, Drawer, ErrorBanner, Field, FilterBar, PageHeader, SearchInput, StatusBadge, Table, humanize } from "../components/ui";

const STATUSES: WorkerStatus[] = ["candidate", "onboarding", "active", "inactive", "terminated"];

/** Preferred name if set, otherwise legal first and last name. */
export const workerName = (w: Worker) => w.preferred_name || `${w.legal_first_name} ${w.legal_last_name}`;

const emptyForm = {
  legal_first_name: "",
  legal_middle_name: "",
  legal_last_name: "",
  preferred_name: "",
  email: "",
  phone: "",
  worker_type: "employee" as WorkerType,
  legal_employer_id: "",
  home_location_id: "",
  flsa_status: "non_exempt" as FlsaStatus,
  contractor_entity: "individual" as ContractorEntity,
  business_name: "",
  start_date: "",
};

export function WorkersPage() {
  const qc = useQueryClient();
  const [filters, setFilters] = useState({ status: "", worker_type: "", q: "" });
  const [form, setForm] = useState(emptyForm);
  const [adding, setAdding] = useState(false);

  const params = new URLSearchParams();
  if (filters.status) params.set("status", filters.status);
  if (filters.worker_type) params.set("worker_type", filters.worker_type);
  if (filters.q.trim()) params.set("q", filters.q.trim());
  const qs = params.toString();

  const list = useQuery({
    queryKey: ["workers", filters],
    queryFn: () => get<Worker[]>(`/workers${qs ? `?${qs}` : ""}`),
  });
  const employers = useQuery({ queryKey: ["legal-employers"], queryFn: () => get<LegalEmployer[]>("/legal-employers") });
  const locations = useQuery({ queryKey: ["work-locations"], queryFn: () => get<WorkLocation[]>("/work-locations") });

  const employerId = form.legal_employer_id || employers.data?.[0]?.id || "";
  const employerName = (id: string) => employers.data?.find((e) => e.id === id)?.name ?? "—";
  const locationName = (id: string | null) => locations.data?.find((l) => l.id === id)?.name ?? "—";

  const create = useMutation({
    mutationFn: () => {
      const isEmployee = form.worker_type === "employee";
      // Workers start as candidates; the server refuses any other status (WP-112). Activation is a hire action.
      const body: NewWorker = {
        legal_first_name: form.legal_first_name,
        legal_middle_name: form.legal_middle_name || null,
        legal_last_name: form.legal_last_name,
        preferred_name: form.preferred_name || null,
        email: form.email || null,
        phone: form.phone || null,
        worker_type: form.worker_type,
        legal_employer_id: employerId,
        home_location_id: form.home_location_id || null,
        flsa_status: isEmployee ? form.flsa_status : null,
        contractor_entity: isEmployee ? null : form.contractor_entity,
        business_name: !isEmployee && form.contractor_entity === "business" ? form.business_name || null : null,
        start_date: form.start_date || null,
      };
      return post<Worker>("/workers", body);
    },
    onSuccess: () => {
      setForm(emptyForm);
      setAdding(false);
      qc.invalidateQueries({ queryKey: ["workers"] });
    },
  });

  const err = create.error instanceof ApiError ? create.error : null;
  const isEmployee = form.worker_type === "employee";

  return (
    <>
      <PageHeader
        title="Workers"
        description="Employees and contractors across every employer."
        action={<Button icon={Plus} onClick={() => setAdding(true)}>Add worker</Button>}
      />
      <FilterBar>
        <SearchInput placeholder="Search by name or email" value={filters.q} onChange={(q) => setFilters({ ...filters, q })} />
        <Field label="Status">
          <select value={filters.status} onChange={(e) => setFilters({ ...filters, status: e.target.value })}>
            <option value="">All</option>
            {STATUSES.map((s) => <option key={s} value={s}>{humanize(s)}</option>)}
          </select>
        </Field>
        <Field label="Type">
          <select value={filters.worker_type} onChange={(e) => setFilters({ ...filters, worker_type: e.target.value })}>
            <option value="">All</option>
            <option value="employee">Employee</option>
            <option value="contractor">Contractor</option>
          </select>
        </Field>
      </FilterBar>
      <ErrorBanner error={list.error} />
      <Table
        rows={list.data ?? []}
        empty="No workers match these filters."
        columns={[
          {
            header: "Name",
            cell: (w) => (
              <span className="name-cell">
                <Avatar name={workerName(w)} />
                <span>
                  <Link to={`/workers/${w.id}`}>{workerName(w)}</Link>
                  {w.email && <small>{w.email}</small>}
                </span>
              </span>
            ),
          },
          { header: "Type", cell: (w) => humanize(w.worker_type) },
          { header: "Status", cell: (w) => <StatusBadge status={w.status} /> },
          { header: "Employer", cell: (w) => employerName(w.legal_employer_id) },
          { header: "Location", cell: (w) => locationName(w.home_location_id) },
        ]}
      />

      <Drawer open={adding} onClose={() => setAdding(false)} title="Add worker" description="New workers start as candidates. Hire them from their profile.">
      <form className="form" onSubmit={(e) => { e.preventDefault(); create.mutate(); }}>
        {err && !err.fields.length && <ErrorBanner error={err} />}
        <div className="row">
          <Field label="Legal first name" error={err?.field("legal_first_name")}>
            <input value={form.legal_first_name} onChange={(e) => setForm({ ...form, legal_first_name: e.target.value })} />
          </Field>
          <Field label="Middle name (optional)" error={err?.field("legal_middle_name")}>
            <input value={form.legal_middle_name} onChange={(e) => setForm({ ...form, legal_middle_name: e.target.value })} />
          </Field>
          <Field label="Legal last name" error={err?.field("legal_last_name")}>
            <input value={form.legal_last_name} onChange={(e) => setForm({ ...form, legal_last_name: e.target.value })} />
          </Field>
        </div>
        <div className="row">
          <Field label="Preferred name (optional)" error={err?.field("preferred_name")}>
            <input value={form.preferred_name} onChange={(e) => setForm({ ...form, preferred_name: e.target.value })} />
          </Field>
          <Field label="Email (optional)" error={err?.field("email")}>
            <input type="email" value={form.email} onChange={(e) => setForm({ ...form, email: e.target.value })} />
          </Field>
          <Field label="Phone (optional)" error={err?.field("phone")}>
            <input value={form.phone} onChange={(e) => setForm({ ...form, phone: e.target.value })} />
          </Field>
        </div>
        <div className="row">
          <Field label="Type" error={err?.field("worker_type")}>
            <select value={form.worker_type} onChange={(e) => setForm({ ...form, worker_type: e.target.value as WorkerType })}>
              <option value="employee">Employee</option>
              <option value="contractor">Contractor</option>
            </select>
          </Field>
          <Field label={form.worker_type === "contractor" ? "Contracting entity" : "Legal employer"} error={err?.field("legal_employer_id")}>
            <select value={employerId} onChange={(e) => setForm({ ...form, legal_employer_id: e.target.value })}>
              {(employers.data ?? []).map((e) => <option key={e.id} value={e.id}>{e.name}</option>)}
            </select>
          </Field>
        </div>
        <div className="row">
          <Field label="Home location (optional)" error={err?.field("home_location_id")}>
            <select value={form.home_location_id} onChange={(e) => setForm({ ...form, home_location_id: e.target.value })}>
              <option value="">None</option>
              {(locations.data ?? []).map((l) => <option key={l.id} value={l.id}>{l.name}</option>)}
            </select>
          </Field>
          <Field label="Start date (optional)" error={err?.field("start_date")}>
            <input type="date" value={form.start_date} onChange={(e) => setForm({ ...form, start_date: e.target.value })} />
          </Field>
        </div>
        {isEmployee ? (
          <Field label="FLSA status" error={err?.field("flsa_status")}>
            <select value={form.flsa_status} onChange={(e) => setForm({ ...form, flsa_status: e.target.value as FlsaStatus })}>
              <option value="non_exempt">Non-exempt</option>
              <option value="exempt">Exempt</option>
            </select>
          </Field>
        ) : (
          <div className="row">
            <Field label="Contractor is" error={err?.field("contractor_entity")}>
              <select value={form.contractor_entity} onChange={(e) => setForm({ ...form, contractor_entity: e.target.value as ContractorEntity })}>
                <option value="individual">An individual</option>
                <option value="business">A business</option>
              </select>
            </Field>
            {form.contractor_entity === "business" && (
              <Field label="Business name" error={err?.field("business_name")}>
                <input value={form.business_name} onChange={(e) => setForm({ ...form, business_name: e.target.value })} />
              </Field>
            )}
          </div>
        )}
        <div className="form-actions">
          <button type="submit" disabled={create.isPending || !employerId}>Add worker</button>
          <Button variant="secondary" onClick={() => setAdding(false)}>Cancel</Button>
        </div>
      </form>
      </Drawer>
    </>
  );
}
