/** Worker detail: profile (PATCH), read-only employment summary, and a hidden sensitive-data panel. */
import { useState } from "react";
import { useParams } from "react-router-dom";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ApiError, api, get, patch } from "../lib/api";
import type { Address, LegalEmployer, SensitiveData, TinType, UpdateWorkerProfile, Worker, WorkLocation } from "../lib/types";
import { ErrorBanner, Field, PageHeader, US_STATES } from "../components/ui";
import { workerName } from "./WorkersPage";

const words = (s: string) => s.replace(/_/g, " ");
const orNull = (s: string) => (s.trim() === "" ? null : s.trim());

export function WorkerDetailPage() {
  const { id = "" } = useParams();
  const worker = useQuery({ queryKey: ["worker", id], queryFn: () => get<Worker>(`/workers/${id}`), enabled: !!id });
  const employers = useQuery({ queryKey: ["legal-employers"], queryFn: () => get<LegalEmployer[]>("/legal-employers") });
  const locations = useQuery({ queryKey: ["work-locations"], queryFn: () => get<WorkLocation[]>("/work-locations") });

  if (worker.error) return <><PageHeader title="Worker" /><ErrorBanner error={worker.error} /></>;
  if (!worker.data) return <p className="muted">Loading…</p>;
  const w = worker.data;
  const employer = employers.data?.find((e) => e.id === w.legal_employer_id)?.name ?? "—";
  const location = locations.data?.find((l) => l.id === w.home_location_id)?.name ?? "—";

  return (
    <>
      <PageHeader title={workerName(w)} />
      <div className="card">
        <h2>Employment</h2>
        <dl className="summary">
          <dt>Type</dt><dd>{words(w.worker_type)}</dd>
          <dt>Status</dt><dd>{words(w.status)}</dd>
          <dt>Legal employer</dt><dd>{employer}</dd>
          <dt>Home location</dt><dd>{location}</dd>
          {w.worker_type === "employee" ? (
            <><dt>FLSA status</dt><dd>{w.flsa_status ? words(w.flsa_status) : "—"}</dd></>
          ) : (
            <>
              <dt>Contractor is</dt><dd>{w.contractor_entity ? words(w.contractor_entity) : "—"}</dd>
              <dt>Business name</dt><dd>{w.business_name ?? "—"}</dd>
            </>
          )}
          <dt>Start date</dt><dd>{w.start_date ?? "—"}</dd>
          <dt>End date</dt><dd>{w.end_date ?? "—"}</dd>
          <dt>TIN (last 4)</dt><dd>{w.tin_last4 ? `•••• ${w.tin_last4}` : "—"}</dd>
        </dl>
        <p className="muted">Status and employment changes are made through personnel actions, not on this page.</p>
      </div>

      {/* Keyed on updated_at so the form re-initializes from the server after each save. */}
      <ProfileForm key={w.updated_at} worker={w} />
      <SensitivePanel workerId={w.id} />
    </>
  );
}

function ProfileForm({ worker: w }: { worker: Worker }) {
  const qc = useQueryClient();
  const [form, setForm] = useState({
    legal_first_name: w.legal_first_name,
    legal_middle_name: w.legal_middle_name ?? "",
    legal_last_name: w.legal_last_name,
    preferred_name: w.preferred_name ?? "",
    email: w.email ?? "",
    phone: w.phone ?? "",
    address: w.address ?? { line1: "", line2: "", city: "", state: "FL", postal_code: "" },
  });
  const setAddr = (k: keyof Address, v: string) => setForm({ ...form, address: { ...form.address, [k]: v } });

  const save = useMutation({
    mutationFn: () => {
      const body: UpdateWorkerProfile = {
        legal_first_name: form.legal_first_name,
        legal_middle_name: orNull(form.legal_middle_name),
        legal_last_name: form.legal_last_name,
        preferred_name: orNull(form.preferred_name),
        email: orNull(form.email),
        phone: orNull(form.phone),
        address: form.address.line1.trim() === "" ? null : { ...form.address, line2: orNull(form.address.line2 ?? "") },
      };
      return patch<Worker>(`/workers/${w.id}`, body);
    },
    onSuccess: () => {
      qc.invalidateQueries({ queryKey: ["worker", w.id] });
      qc.invalidateQueries({ queryKey: ["workers"] });
    },
  });
  const err = save.error instanceof ApiError ? save.error : null;

  return (
    <form className="card form" onSubmit={(e) => { e.preventDefault(); save.mutate(); }}>
      <h2>Profile</h2>
      {err && !err.fields.length && <ErrorBanner error={err} />}
      <div className="row">
        <Field label="Legal first name" error={err?.field("legal_first_name")}>
          <input value={form.legal_first_name} onChange={(e) => setForm({ ...form, legal_first_name: e.target.value })} />
        </Field>
        <Field label="Middle name" error={err?.field("legal_middle_name")}>
          <input value={form.legal_middle_name} onChange={(e) => setForm({ ...form, legal_middle_name: e.target.value })} />
        </Field>
        <Field label="Legal last name" error={err?.field("legal_last_name")}>
          <input value={form.legal_last_name} onChange={(e) => setForm({ ...form, legal_last_name: e.target.value })} />
        </Field>
      </div>
      <Field label="Preferred name" error={err?.field("preferred_name")}>
        <input value={form.preferred_name} onChange={(e) => setForm({ ...form, preferred_name: e.target.value })} />
      </Field>
      <div className="row">
        <Field label="Email" error={err?.field("email")}>
          <input type="email" value={form.email} onChange={(e) => setForm({ ...form, email: e.target.value })} />
        </Field>
        <Field label="Phone" error={err?.field("phone")}>
          <input value={form.phone} onChange={(e) => setForm({ ...form, phone: e.target.value })} />
        </Field>
      </div>
      <Field label="Address" error={err?.field("address.line1")}>
        <input value={form.address.line1} onChange={(e) => setAddr("line1", e.target.value)} />
      </Field>
      <div className="row">
        <Field label="City" error={err?.field("address.city")}>
          <input value={form.address.city} onChange={(e) => setAddr("city", e.target.value)} />
        </Field>
        <Field label="State" error={err?.field("address.state")}>
          <select value={form.address.state} onChange={(e) => setAddr("state", e.target.value)}>
            {US_STATES.map((s) => <option key={s}>{s}</option>)}
          </select>
        </Field>
        <Field label="ZIP" error={err?.field("address.postal_code")}>
          <input value={form.address.postal_code} onChange={(e) => setAddr("postal_code", e.target.value)} />
        </Field>
      </div>
      <button type="submit" disabled={save.isPending}>Save profile</button>
    </form>
  );
}

function SensitivePanel({ workerId }: { workerId: string }) {
  const [revealed, setRevealed] = useState(false);
  const data = useQuery({
    queryKey: ["worker-sensitive", workerId],
    queryFn: () => get<SensitiveData>(`/workers/${workerId}/sensitive`),
    enabled: revealed,
  });

  if (!revealed) {
    return (
      <div className="card">
        <h2>Sensitive data</h2>
        <button onClick={() => setRevealed(true)}>Reveal</button>
      </div>
    );
  }
  return (
    <div className="card">
      <h2>Sensitive data</h2>
      <ErrorBanner error={data.error} />
      {data.data ? <SensitiveForm workerId={workerId} initial={data.data} /> : <p className="muted">Loading…</p>}
    </div>
  );
}

/** PUT replaces the whole record, so every field is sent: empty fields are sent as null and cleared. */
function SensitiveForm({ workerId, initial }: { workerId: string; initial: SensitiveData }) {
  const qc = useQueryClient();
  const [form, setForm] = useState({
    tin: initial.tin ?? "",
    tin_type: (initial.tin_type ?? "") as TinType | "",
    date_of_birth: initial.date_of_birth ?? "",
    bank_routing: initial.bank_routing ?? "",
    bank_account: initial.bank_account ?? "",
  });

  const save = useMutation({
    mutationFn: () => {
      const body: SensitiveData = {
        tin: orNull(form.tin),
        tin_type: form.tin_type || null,
        date_of_birth: orNull(form.date_of_birth),
        bank_routing: orNull(form.bank_routing),
        bank_account: orNull(form.bank_account),
      };
      return api<Worker>("PUT", `/workers/${workerId}/sensitive`, body);
    },
    onSuccess: () => {
      qc.invalidateQueries({ queryKey: ["worker-sensitive", workerId] });
      qc.invalidateQueries({ queryKey: ["worker", workerId] });
    },
  });
  const err = save.error instanceof ApiError ? save.error : null;

  return (
    <form className="form" onSubmit={(e) => { e.preventDefault(); save.mutate(); }}>
      {err && !err.fields.length && <ErrorBanner error={err} />}
      <div className="row">
        <Field label="Tax ID (SSN or EIN)" error={err?.field("tin")}>
          <input value={form.tin} onChange={(e) => setForm({ ...form, tin: e.target.value })} />
        </Field>
        <Field label="Tax ID type" error={err?.field("tin_type")}>
          <select value={form.tin_type} onChange={(e) => setForm({ ...form, tin_type: e.target.value as TinType | "" })}>
            <option value="">None</option>
            <option value="ssn">SSN</option>
            <option value="ein">EIN</option>
          </select>
        </Field>
      </div>
      <Field label="Date of birth" error={err?.field("date_of_birth")}>
        <input type="date" value={form.date_of_birth} onChange={(e) => setForm({ ...form, date_of_birth: e.target.value })} />
      </Field>
      <div className="row">
        <Field label="Bank routing number" error={err?.field("bank_routing")}>
          <input value={form.bank_routing} onChange={(e) => setForm({ ...form, bank_routing: e.target.value })} />
        </Field>
        <Field label="Bank account number" error={err?.field("bank_account")}>
          <input value={form.bank_account} onChange={(e) => setForm({ ...form, bank_account: e.target.value })} />
        </Field>
      </div>
      <button type="submit" disabled={save.isPending}>Save sensitive data</button>
      {save.isSuccess && <small className="muted">Saved.</small>}
    </form>
  );
}
