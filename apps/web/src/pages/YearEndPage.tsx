/** Year-end (WP-412): pick a tax year and legal employer, prepare the year's W-2 and 1099-NEC forms, track each form's
 * status, attach the filed document (uploaded as a tax form for that worker), and download the 1099-NEC CSV.
 * Prepare and status changes need pay manage. Listing needs pay read. The 1099 CSV needs sensitive read (it carries
 * TINs), so the button is hidden for everyone else. Uploads need documents write. */
import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { get, patch, post } from "../lib/api";
import type { AccessRole, LegalEmployer, NewWorkerDocument, Worker, WorkerDocument, YearEndForm, YearEndFormKind, YearEndFormStatus, YearEndSummary } from "../lib/types";
import { ErrorBanner, Field, PageHeader, Table } from "../components/ui";
import { can, fmtMoney, useMe } from "./TimeEntriesPage";
import { workerName } from "./WorkersPage";
import { readFileBase64 } from "../components/TrainingPanel";
import { fetchFile, labelOf, saveBlob } from "./PayRunsPage";

const FORM_STATUSES: YearEndFormStatus[] = ["not_started", "data_ready", "filed", "delivered", "corrected"];
/** Roles that hold SensitiveRead and DocumentsWrite (crates/core/src/auth.rs). Used only to show controls; the API decides. */
const SENSITIVE_ROLES: AccessRole[] = ["owner", "hr_admin", "payroll_admin"];
const MAX_UPLOAD_BYTES = 10 * 1024 * 1024;

const kindLabel = (k: YearEndFormKind) => (k === "w2" ? "W-2" : "1099-NEC");

export function YearEndPage() {
  const qc = useQueryClient();
  const me = useMe();
  const canManage = can(me.data, "payManage");
  const canRead = can(me.data, "payRead");
  const roles = me.data?.roles ?? [];
  const canSensitive = roles.some((r) => SENSITIVE_ROLES.includes(r));
  // Attaching a document also sets the form's status, which needs pay manage.
  const canAttach = canManage && canSensitive;

  const [year, setYear] = useState(new Date().getFullYear());
  const [employerId, setEmployerId] = useState("");
  const [notice, setNotice] = useState<string | null>(null);

  const yearValid = Number.isInteger(year) && year >= 2000 && year <= 2100;
  const employers = useQuery({ queryKey: ["legal-employers"], queryFn: () => get<LegalEmployer[]>("/legal-employers") });
  const workers = useQuery({ queryKey: ["workers"], queryFn: () => get<Worker[]>("/workers"), enabled: canRead });
  const forms = useQuery({
    queryKey: ["year-end-forms", year, employerId],
    queryFn: () => get<YearEndForm[]>(`/year-end/${year}?legal_employer_id=${employerId}`),
    enabled: canRead && yearValid && employerId !== "",
  });
  const summary = useQuery({
    queryKey: ["year-end-summary", year],
    queryFn: () => get<YearEndSummary>(`/year-end/${year}/summary`),
    enabled: canRead && yearValid,
  });

  const nameOf = (id: string) => {
    const w = workers.data?.find((x) => x.id === id);
    return w ? workerName(w) : id;
  };

  const prepare = useMutation({
    mutationFn: () => post<YearEndForm[]>(`/year-end/${year}/prepare`, { legal_employer_id: employerId }),
    onSuccess: (list) => {
      setNotice(`Prepared ${list.length} form(s) for ${year}.`);
      qc.invalidateQueries({ queryKey: ["year-end-forms"] });
      qc.invalidateQueries({ queryKey: ["year-end-summary"] });
    },
  });
  const setStatus = useMutation({
    mutationFn: ({ form, status }: { form: YearEndForm; status: YearEndFormStatus }) =>
      patch<YearEndForm>(`/year-end/forms/${form.id}`, { status }),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["year-end-forms"] }),
  });
  const attach = useMutation({
    mutationFn: async ({ form, file }: { form: YearEndForm; file: File }) => {
      if (file.size > MAX_UPLOAD_BYTES) throw new Error("The file must be at most 10 MB.");
      const doc: NewWorkerDocument = {
        worker_id: form.worker_id,
        category: "tax_form",
        title: `${kindLabel(form.kind)} ${form.tax_year} · ${nameOf(form.worker_id)}`,
        filename: file.name,
        content_type: file.type || "application/octet-stream",
        content_base64: await readFileBase64(file),
        expires_on: null,
        confidential: false,
      };
      const saved = await post<WorkerDocument>("/documents", doc);
      return patch<YearEndForm>(`/year-end/forms/${form.id}`, { status: form.status, document_id: saved.id });
    },
    onSuccess: () => {
      setNotice("Filed document attached.");
      qc.invalidateQueries({ queryKey: ["year-end-forms"] });
    },
  });
  const download1099 = useMutation({
    mutationFn: () => fetchFile(`/year-end/${year}/1099-nec.csv?legal_employer_id=${employerId}`, `1099-nec-${year}.csv`),
    onSuccess: ({ blob, filename }) => saveBlob(blob, filename),
  });

  const failure = prepare.error ?? setStatus.error ?? attach.error ?? download1099.error ?? forms.error ?? summary.error;
  const totalFor = (kind: YearEndFormKind) => (summary.data?.totals ?? []).filter((t) => t.kind === kind);
  const sumCents = (kind: YearEndFormKind) => totalFor(kind).reduce((acc, t) => acc + t.total, 0);

  return (
    <>
      <PageHeader title="Year end" />
      <ErrorBanner error={failure} />
      {notice && <div className="banner ok">{notice}</div>}

      <div className="row">
        <Field label="Tax year">
          <input type="number" min={2000} max={2100} value={year} onChange={(e) => setYear(Number(e.target.value))} />
        </Field>
        <label className="field">
          <span>Legal employer</span>
          <select value={employerId} onChange={(e) => setEmployerId(e.target.value)}>
            <option value="">Choose an employer</option>
            {(employers.data ?? []).map((e) => (
              <option key={e.id} value={e.id}>{e.name}</option>
            ))}
          </select>
        </label>
      </div>

      {(canManage || canSensitive) && (
        <div className="row">
          {canManage && (
            <button onClick={() => prepare.mutate()} disabled={!yearValid || employerId === "" || prepare.isPending}>
              Prepare {year}
            </button>
          )}
          {canSensitive && (
            <button className="link" onClick={() => download1099.mutate()} disabled={!yearValid || employerId === "" || download1099.isPending}>
              Download 1099-NEC CSV
            </button>
          )}
        </div>
      )}

      {employerId === "" ? (
        <p className="muted">Choose a legal employer to see its forms for {year}.</p>
      ) : forms.isLoading ? (
        <p className="muted">Loading…</p>
      ) : (
        <Table<YearEndForm>
          rows={forms.data ?? []}
          empty={`No forms for ${year} yet. Prepare them once the year's pay runs are locked and contractor payments are recorded.`}
          columns={[
            { header: "Form", cell: (f) => kindLabel(f.kind) },
            { header: "Worker", cell: (f) => nameOf(f.worker_id) },
            { header: "Amount", cell: (f) => fmtMoney(f.box1_or_wages) },
            {
              header: "Status",
              cell: (f) =>
                canManage ? (
                  <select
                    aria-label="Form status"
                    value={f.status}
                    disabled={setStatus.isPending}
                    onChange={(e) => setStatus.mutate({ form: f, status: e.target.value as YearEndFormStatus })}
                  >
                    {FORM_STATUSES.map((s) => (
                      <option key={s} value={s}>{labelOf(s)}</option>
                    ))}
                  </select>
                ) : (
                  labelOf(f.status)
                ),
            },
            { header: "Filed document", cell: (f) => (f.document_id ? "Attached" : "—") },
            { header: "Notes", cell: (f) => f.notes ?? "—" },
            {
              header: "",
              cell: (f) =>
                canAttach ? (
                  <label className="field">
                    <span>Attach filed document</span>
                    <input
                      type="file"
                      aria-label="Attach filed document"
                      disabled={attach.isPending}
                      onChange={(e) => {
                        const file = e.target.files?.[0];
                        e.target.value = "";
                        if (file) attach.mutate({ form: f, file });
                      }}
                    />
                  </label>
                ) : null,
            },
          ]}
        />
      )}

      <section className="card">
        <h2>{year} summary (all employers)</h2>
        <ErrorBanner error={summary.error} />
        {summary.data && (
          <>
            <Table
              rows={summary.data.counts}
              empty="Nothing is prepared for this year yet."
              columns={[
                { header: "Form", cell: (c) => kindLabel(c.kind) },
                { header: "Status", cell: (c) => labelOf(c.status) },
                { header: "Forms", cell: (c) => c.count },
              ]}
            />
            <p className="muted">
              W-2 total {fmtMoney(sumCents("w2"))} across {totalFor("w2").length} worker(s). 1099-NEC total{" "}
              {fmtMoney(sumCents("nec1099"))} across {totalFor("nec1099").length} worker(s).
            </p>
          </>
        )}
      </section>
    </>
  );
}
