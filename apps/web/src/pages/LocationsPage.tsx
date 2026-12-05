import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ApiError, get, post } from "../lib/api";
import type { Address, LegalEmployer, WorkLocation } from "../lib/types";
import { ErrorBanner, Field, PageHeader, Table, US_STATES } from "../components/ui";

const ZONES = ["America/New_York", "America/Chicago", "America/Denver", "America/Phoenix", "America/Los_Angeles", "America/Anchorage", "Pacific/Honolulu"];

export function LocationsPage() {
  const qc = useQueryClient();
  const employers = useQuery({ queryKey: ["legal-employers"], queryFn: () => get<LegalEmployer[]>("/legal-employers") });
  const list = useQuery({ queryKey: ["work-locations"], queryFn: () => get<WorkLocation[]>("/work-locations") });
  const [form, setForm] = useState({ legal_employer_id: "", name: "", time_zone: "America/New_York", address: { line1: "", city: "", state: "FL", postal_code: "" } as Address });
  const create = useMutation({
    mutationFn: () => post<WorkLocation>("/work-locations", { ...form, legal_employer_id: form.legal_employer_id || employers.data?.[0]?.id }),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["work-locations"] }),
  });
  const err = create.error instanceof ApiError ? create.error : null;
  const employerName = (id: string) => employers.data?.find((e) => e.id === id)?.name ?? "—";
  const setAddr = (k: keyof Address, v: string) => setForm({ ...form, address: { ...form.address, [k]: v } });

  return (
    <>
      <PageHeader title="Work locations" />
      <ErrorBanner error={list.error} />
      <Table
        rows={list.data ?? []}
        empty="No work locations yet."
        columns={[
          { header: "Name", cell: (l) => l.name },
          { header: "Employer", cell: (l) => employerName(l.legal_employer_id) },
          { header: "City", cell: (l) => `${l.address.city}, ${l.address.state}` },
          { header: "Time zone", cell: (l) => l.time_zone },
        ]}
      />
      <form className="card form" onSubmit={(e) => { e.preventDefault(); create.mutate(); }}>
        <h2>Add work location</h2>
        {err && !err.fields.length && <ErrorBanner error={err} />}
        <Field label="Legal employer" error={err?.field("legal_employer_id")}>
          <select value={form.legal_employer_id} onChange={(e) => setForm({ ...form, legal_employer_id: e.target.value })}>
            {(employers.data ?? []).map((e) => <option key={e.id} value={e.id}>{e.name}</option>)}
          </select>
        </Field>
        <Field label="Name" error={err?.field("name")}>
          <input value={form.name} onChange={(e) => setForm({ ...form, name: e.target.value })} />
        </Field>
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
        <Field label="Time zone" error={err?.field("time_zone")}>
          <select value={form.time_zone} onChange={(e) => setForm({ ...form, time_zone: e.target.value })}>
            {ZONES.map((z) => <option key={z}>{z}</option>)}
          </select>
        </Field>
        <button type="submit" disabled={create.isPending}>Add location</button>
      </form>
    </>
  );
}
