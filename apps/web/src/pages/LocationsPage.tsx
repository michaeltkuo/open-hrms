/** Work locations: list, create, and edit (PATCH changed fields only). The employer is fixed once a location exists. */
import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ApiError, get, patch, post } from "../lib/api";
import type { Address, LegalEmployer, UpdateWorkLocation, WorkLocation } from "../lib/types";
import { Plus } from "lucide-react";
import { Button, Drawer, ErrorBanner, Field, PageHeader, Table, US_STATES } from "../components/ui";

const ZONES = ["America/New_York", "America/Chicago", "America/Denver", "America/Phoenix", "America/Los_Angeles", "America/Anchorage", "Pacific/Honolulu"];

const emptyForm = {
  legal_employer_id: "",
  name: "",
  time_zone: "America/New_York",
  address: { line1: "", city: "", state: "FL", postal_code: "" } as Address,
};
type Form = typeof emptyForm;

/** The form state for an existing location. */
const formFrom = (l: WorkLocation): Form => ({
  legal_employer_id: l.legal_employer_id,
  name: l.name,
  time_zone: l.time_zone,
  address: l.address,
});

/** Only the fields that differ from the saved location. */
function changedFields(orig: WorkLocation, f: Form): UpdateWorkLocation {
  const body: UpdateWorkLocation = {};
  if (f.name !== orig.name) body.name = f.name;
  if (f.time_zone !== orig.time_zone) body.time_zone = f.time_zone;
  if (JSON.stringify(f.address) !== JSON.stringify(orig.address)) body.address = f.address;
  return body;
}

export function LocationsPage() {
  const qc = useQueryClient();
  const employers = useQuery({ queryKey: ["legal-employers"], queryFn: () => get<LegalEmployer[]>("/legal-employers") });
  const list = useQuery({ queryKey: ["work-locations"], queryFn: () => get<WorkLocation[]>("/work-locations") });
  const [form, setForm] = useState<Form>(emptyForm);
  const [editing, setEditing] = useState<WorkLocation | null>(null);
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
  const startEdit = (l: WorkLocation) => {
    setEditing(l);
    setForm(formFrom(l));
    setOpen(true);
  };

  const create = useMutation({
    mutationFn: () => post<WorkLocation>("/work-locations", { ...form, legal_employer_id: form.legal_employer_id || employers.data?.[0]?.id }),
    onSuccess: () => {
      cancelEdit();
      qc.invalidateQueries({ queryKey: ["work-locations"] });
    },
  });
  const update = useMutation({
    mutationFn: (orig: WorkLocation) => {
      const body = changedFields(orig, form);
      return Object.keys(body).length === 0 ? Promise.resolve(orig) : patch<WorkLocation>(`/work-locations/${orig.id}`, body);
    },
    onSuccess: () => {
      cancelEdit();
      qc.invalidateQueries({ queryKey: ["work-locations"] });
    },
  });

  const failure = editing ? update.error : create.error;
  const err = failure instanceof ApiError ? failure : null;
  const employerName = (id: string) => employers.data?.find((e) => e.id === id)?.name ?? "—";
  const setAddr = (k: keyof Address, v: string) => setForm({ ...form, address: { ...form.address, [k]: v } });

  return (
    <>
      <PageHeader
        title="Work locations"
        description="The sites where your people work."
        action={<Button icon={Plus} onClick={startNew}>Add location</Button>}
      />
      <ErrorBanner error={list.error} />
      <Table
        rows={list.data ?? []}
        empty="No work locations yet. Add the sites where your people work."
        columns={[
          { header: "Name", cell: (l) => l.name },
          { header: "Employer", cell: (l) => employerName(l.legal_employer_id) },
          { header: "City", cell: (l) => `${l.address.city}, ${l.address.state}` },
          { header: "Time zone", cell: (l) => l.time_zone },
          { header: "", cell: (l) => <button className="link" onClick={() => startEdit(l)}>Edit</button> },
        ]}
      />

      <Drawer open={open} onClose={cancelEdit} title={editing ? `Edit ${editing.name}` : "Add work location"}>
      <form
        className="form"
        onSubmit={(e) => {
          e.preventDefault();
          if (editing) update.mutate(editing);
          else create.mutate();
        }}
      >
        {err && !err.fields.length && <ErrorBanner error={err} />}
        <Field label="Legal employer" error={err?.field("legal_employer_id")}>
          <select
            value={editing ? editing.legal_employer_id : form.legal_employer_id}
            disabled={editing !== null}
            onChange={(e) => setForm({ ...form, legal_employer_id: e.target.value })}
          >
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
        <div className="form-actions">
          <button type="submit" disabled={create.isPending || update.isPending}>
            {editing ? "Save changes" : "Add location"}
          </button>
          <Button variant="secondary" onClick={cancelEdit}>Cancel</Button>
        </div>
      </form>
      </Drawer>
    </>
  );
}
