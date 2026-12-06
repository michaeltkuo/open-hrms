/**
 * REFERENCE PAGE (WP-000). Copy this shape for new list + create pages:
 * useQuery for the list, a create form with useMutation, field errors from ApiError.
 * WP-115 adds an Edit button per row: the same form, pre-filled, saved with PATCH (changed fields only).
 */
import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ApiError, get, patch, post } from "../lib/api";
import type { Address, LegalEmployer, UpdateLegalEmployer } from "../lib/types";
import { ErrorBanner, Field, PageHeader, Table, US_STATES } from "../components/ui";

const emptyAddress: Address = { line1: "", line2: "", city: "", state: "FL", postal_code: "" };
const emptyForm = { name: "", ein: "", address: emptyAddress };
type Form = typeof emptyForm;

/** The form state for an existing employer. */
const formFrom = (e: LegalEmployer): Form => ({ name: e.name, ein: e.ein ?? "", address: e.address });

/** Only the fields that differ from the saved employer. A cleared EIN is sent as null. */
function changedFields(orig: LegalEmployer, f: Form): UpdateLegalEmployer {
  const body: UpdateLegalEmployer = {};
  if (f.name !== orig.name) body.name = f.name;
  const ein = f.ein.trim() === "" ? null : f.ein;
  if (ein !== orig.ein) body.ein = ein;
  if (JSON.stringify(f.address) !== JSON.stringify(orig.address)) body.address = f.address;
  return body;
}

export function EmployersPage() {
  const qc = useQueryClient();
  const list = useQuery({ queryKey: ["legal-employers"], queryFn: () => get<LegalEmployer[]>("/legal-employers") });
  const [form, setForm] = useState<Form>(emptyForm);
  const [editing, setEditing] = useState<LegalEmployer | null>(null);

  const cancelEdit = () => {
    setEditing(null);
    setForm(emptyForm);
  };
  const startEdit = (e: LegalEmployer) => {
    setEditing(e);
    setForm(formFrom(e));
  };

  const create = useMutation({
    mutationFn: () => post<LegalEmployer>("/legal-employers", { ...form, ein: form.ein || null }),
    onSuccess: () => {
      setForm(emptyForm);
      qc.invalidateQueries({ queryKey: ["legal-employers"] });
    },
  });
  const update = useMutation({
    mutationFn: (orig: LegalEmployer) => {
      const body = changedFields(orig, form);
      return Object.keys(body).length === 0 ? Promise.resolve(orig) : patch<LegalEmployer>(`/legal-employers/${orig.id}`, body);
    },
    onSuccess: () => {
      cancelEdit();
      qc.invalidateQueries({ queryKey: ["legal-employers"] });
    },
  });
  const toggle = useMutation({
    mutationFn: (e: LegalEmployer) => patch(`/legal-employers/${e.id}`, { active: !e.active }),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["legal-employers"] }),
  });

  const failure = editing ? update.error : create.error;
  const err = failure instanceof ApiError ? failure : null;
  const setAddr = (k: keyof Address, v: string) => setForm({ ...form, address: { ...form.address, [k]: v } });

  return (
    <>
      <PageHeader title="Legal employers" />
      <ErrorBanner error={list.error ?? toggle.error} />
      <Table
        rows={list.data ?? []}
        empty="No legal employers yet. Add the company that employs people below."
        columns={[
          { header: "Name", cell: (e) => e.name },
          { header: "EIN", cell: (e) => e.ein ?? "—" },
          { header: "State", cell: (e) => e.address.state },
          { header: "Status", cell: (e) => (e.active ? "Active" : "Inactive") },
          {
            header: "",
            cell: (e) => (
              <>
                <button className="link" onClick={() => startEdit(e)}>Edit</button>{" "}
                <button className="link" onClick={() => toggle.mutate(e)}>{e.active ? "Deactivate" : "Activate"}</button>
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
        <h2>{editing ? `Edit ${editing.name}` : "Add legal employer"}</h2>
        {err && !err.fields.length && <ErrorBanner error={err} />}
        <Field label="Legal name" error={err?.field("name")}>
          <input value={form.name} onChange={(e) => setForm({ ...form, name: e.target.value })} />
        </Field>
        <Field label="EIN (optional)" error={err?.field("ein")}>
          <input placeholder="12-3456789" value={form.ein} onChange={(e) => setForm({ ...form, ein: e.target.value })} />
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
        <button type="submit" disabled={create.isPending || update.isPending}>
          {editing ? "Save changes" : "Add employer"}
        </button>
        {editing && <button type="button" className="link" onClick={cancelEdit}>Cancel</button>}
      </form>
    </>
  );
}
