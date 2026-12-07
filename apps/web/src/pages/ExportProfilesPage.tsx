/** Export profiles (WP-412): the built-in payroll layouts (read only) and the organization's own profiles. A custom
 * profile sets the columns and their headers, the payroll code for each earning type, the granularity (one line per
 * earning, or one row per worker), whether contractors are included, and the date format. Needs pay manage. */
import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ApiError, get, patch, post } from "../lib/api";
import type {
  ExportColumnKey,
  ExportColumnSpec,
  ExportGranularity,
  ExportProfile,
  ExportProfileNew,
  ExportProfileUpdate,
  PayEarningType,
} from "../lib/types";
import { ErrorBanner, Field, PageHeader, Table } from "../components/ui";
import { can, useMe } from "./TimeEntriesPage";
import { EARNING_TYPES, labelOf } from "./PayRunsPage";

/** Every column an export can print (crates/core/src/exports.rs Column). */
const EXPORT_COLUMNS: ExportColumnKey[] = [
  "worker_name",
  "legal_last_name",
  "legal_first_name",
  "employee_type",
  "email",
  "external_id",
  "earning_code",
  "earning_name",
  "hours",
  "rate",
  "amount",
  "period_start",
  "period_end",
  "pay_date",
  "role",
  "memo",
];
const GRANULARITIES: ExportGranularity[] = ["line_per_earning", "row_per_worker"];
type CodeMap = Record<PayEarningType, string>;

interface ProfileForm {
  name: string;
  granularity: ExportGranularity;
  dateFormat: string;
  includeContractors: boolean;
  columns: ExportColumnSpec[];
  codes: CodeMap;
}

const blankCodes = (): CodeMap => Object.fromEntries(EARNING_TYPES.map((t) => [t, ""])) as CodeMap;

const emptyForm = (): ProfileForm => ({
  name: "",
  granularity: "line_per_earning",
  dateFormat: "%Y-%m-%d",
  includeContractors: false,
  columns: [
    { column: "worker_name", header: "Name" },
    { column: "amount", header: "Amount" },
  ],
  codes: blankCodes(),
});

/** The form state for an existing custom profile. */
const formFrom = (p: ExportProfile): ProfileForm => ({
  name: p.name,
  granularity: p.granularity,
  dateFormat: p.date_format,
  includeContractors: p.include_contractors,
  columns: p.columns.map((c) => ({ ...c })),
  codes: Object.fromEntries(EARNING_TYPES.map((t) => [t, p.earning_codes[t] ?? ""])) as CodeMap,
});

/** Codes that have text, trimmed. Blank codes are left out so the server stores only the ones set. */
const setCodes = (codes: CodeMap): Partial<Record<PayEarningType, string>> => {
  const out: Partial<Record<PayEarningType, string>> = {};
  for (const t of EARNING_TYPES) {
    const v = codes[t].trim();
    if (v !== "") out[t] = v;
  }
  return out;
};

export function ExportProfilesPage() {
  const qc = useQueryClient();
  const me = useMe();
  const canManage = can(me.data, "payManage");

  const [editing, setEditing] = useState<ExportProfile | null>(null);
  const [form, setForm] = useState<ProfileForm>(emptyForm);
  const [notice, setNotice] = useState<string | null>(null);

  const profiles = useQuery({
    queryKey: ["export-profiles"],
    queryFn: () => get<ExportProfile[]>("/export-profiles"),
    enabled: canManage,
  });

  const cancelEdit = () => {
    setEditing(null);
    setForm(emptyForm());
  };
  const startEdit = (p: ExportProfile) => {
    setEditing(p);
    setForm(formFrom(p));
    setNotice(null);
  };

  const save = useMutation({
    mutationFn: () => {
      if (editing) {
        const body: ExportProfileUpdate = {
          name: form.name.trim(),
          columns: form.columns,
          granularity: form.granularity,
          earning_codes: setCodes(form.codes),
          include_contractors: form.includeContractors,
          date_format: form.dateFormat.trim(),
        };
        return patch<ExportProfile>(`/export-profiles/${editing.id}`, body);
      }
      const body: ExportProfileNew = {
        name: form.name.trim(),
        columns: form.columns,
        granularity: form.granularity,
        earning_codes: setCodes(form.codes),
        include_contractors: form.includeContractors,
        date_format: form.dateFormat.trim(),
      };
      return post<ExportProfile>("/export-profiles", body);
    },
    onSuccess: (p) => {
      setNotice(editing ? `Saved ${p.name}.` : `Created ${p.name}.`);
      cancelEdit();
      qc.invalidateQueries({ queryKey: ["export-profiles"] });
    },
  });

  const err = save.error instanceof ApiError ? save.error : null;
  const setColumn = (i: number, patchRow: Partial<ExportColumnSpec>) =>
    setForm((f) => ({ ...f, columns: f.columns.map((c, j) => (j === i ? { ...c, ...patchRow } : c)) }));
  const moveColumn = (i: number, delta: number) =>
    setForm((f) => {
      const j = i + delta;
      if (j < 0 || j >= f.columns.length) return f;
      const columns = [...f.columns];
      [columns[i], columns[j]] = [columns[j], columns[i]];
      return { ...f, columns };
    });
  const removeColumn = (i: number) => setForm((f) => ({ ...f, columns: f.columns.filter((_, j) => j !== i) }));
  const addColumn = () => setForm((f) => ({ ...f, columns: [...f.columns, { column: "memo", header: "Memo" }] }));

  return (
    <>
      <PageHeader title="Export profiles" />
      <ErrorBanner error={profiles.error} />
      {notice && <div className="banner ok">{notice}</div>}

      {canManage && (
        <Table<ExportProfile>
          rows={profiles.data ?? []}
          empty="No export profiles yet."
          columns={[
            { header: "Name", cell: (p) => p.name },
            { header: "Kind", cell: (p) => (p.builtin ? "Built-in (read only)" : "Custom") },
            { header: "Granularity", cell: (p) => labelOf(p.granularity) },
            { header: "Columns", cell: (p) => p.columns.map((c) => c.header).join(", ") || "—" },
            { header: "Contractors", cell: (p) => (p.include_contractors ? "Included" : "Excluded") },
            { header: "Date format", cell: (p) => p.date_format },
            {
              header: "",
              cell: (p) => (p.builtin ? null : <button className="link" onClick={() => startEdit(p)}>Edit</button>),
            },
          ]}
        />
      )}

      {canManage && (
        <form
          className="card form"
          onSubmit={(e) => {
            e.preventDefault();
            save.mutate();
          }}
        >
          <h2>{editing ? `Edit ${editing.name}` : "Add custom profile"}</h2>
          {err && !err.fields.length && <ErrorBanner error={err} />}

          <div className="row">
            <Field label="Name" error={err?.field("name")}>
              <input value={form.name} onChange={(e) => setForm({ ...form, name: e.target.value })} />
            </Field>
            <Field label="Granularity" error={err?.field("granularity")}>
              <select value={form.granularity} onChange={(e) => setForm({ ...form, granularity: e.target.value as ExportGranularity })}>
                {GRANULARITIES.map((g) => (
                  <option key={g} value={g}>{labelOf(g)}</option>
                ))}
              </select>
            </Field>
            <Field label="Date format (strftime)" error={err?.field("date_format")}>
              <input value={form.dateFormat} onChange={(e) => setForm({ ...form, dateFormat: e.target.value })} />
            </Field>
          </div>
          <label className="field check">
            <input type="checkbox" checked={form.includeContractors} onChange={(e) => setForm({ ...form, includeContractors: e.target.checked })} />
            <span>Include contractors</span>
          </label>

          <fieldset>
            <legend>Columns, in print order</legend>
            {err?.field("columns") && <small className="error">{err.field("columns")}</small>}
            {form.columns.map((c, i) => (
              <div className="row-actions" key={i}>
                <select aria-label={`Column ${i + 1}`} value={c.column} onChange={(e) => setColumn(i, { column: e.target.value as ExportColumnKey })}>
                  {EXPORT_COLUMNS.map((k) => (
                    <option key={k} value={k}>{labelOf(k)}</option>
                  ))}
                </select>
                <input aria-label={`Header for column ${i + 1}`} placeholder="Header" value={c.header} onChange={(e) => setColumn(i, { header: e.target.value })} />
                <button type="button" className="link" onClick={() => moveColumn(i, -1)} disabled={i === 0}>Up</button>
                <button type="button" className="link" onClick={() => moveColumn(i, 1)} disabled={i === form.columns.length - 1}>Down</button>
                <button type="button" className="link" onClick={() => removeColumn(i)}>Remove</button>
              </div>
            ))}
            <button type="button" className="link" onClick={addColumn}>Add column</button>
          </fieldset>

          <fieldset>
            <legend>Payroll earning codes (blank leaves a type out)</legend>
            {err?.field("earning_codes") && <small className="error">{err.field("earning_codes")}</small>}
            <div className="row">
              {EARNING_TYPES.map((t) => (
                <Field key={t} label={labelOf(t)}>
                  <input value={form.codes[t]} onChange={(e) => setForm({ ...form, codes: { ...form.codes, [t]: e.target.value } })} />
                </Field>
              ))}
            </div>
          </fieldset>

          <div className="row-actions">
            <button type="submit" disabled={save.isPending}>
              {editing ? "Save changes" : "Add profile"}
            </button>
            {editing && <button type="button" className="link" onClick={cancelEdit}>Cancel</button>}
          </div>
        </form>
      )}
      {!canManage && <p className="muted">Export profiles are managed by a payroll admin.</p>}
    </>
  );
}
