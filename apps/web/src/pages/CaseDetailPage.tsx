/** One HR case (WP-503, human-only): parties, the append-only timeline (notes, interviews, evidence), assignment,
 * status and outcome. Evidence uploads go through POST /documents, so that option needs `DocumentsWrite`. */
import { useState } from "react";
import { Link, useParams } from "react-router-dom";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ApiError, get, patch, post } from "../lib/api";
import type {
  AccessRole,
  Case,
  CaseAssignee,
  CaseEntry,
  CaseParty,
  CasePartyRole,
  CaseStatus,
  NewCaseEntry,
  NewCaseParty,
  NewWorkerDocument,
  UpdateCase,
  Worker,
  WorkerDocument,
} from "../lib/types";
import { ErrorBanner, Field, PageHeader, Table } from "../components/ui";
import { errorText, useCurrentUser } from "../components/TimeOffPanel";
import { readFileBase64 } from "../components/TrainingPanel";
import { CASE_STATUS_LABELS, CASE_TYPE_LABELS, INTAKE_LABELS } from "./CasesPage";

const CASE_ROLES: AccessRole[] = ["owner", "hr_admin", "investigator"];
const DOCUMENT_ROLES: AccessRole[] = ["owner", "hr_admin", "payroll_admin"];
const MAX_BYTES = 10 * 1024 * 1024;

const PARTY_LABELS: Record<CasePartyRole, string> = {
  reporter: "Reporter",
  subject: "Subject",
  witness: "Witness",
  affected: "Affected person",
};

const ENTRY_LABELS: Record<string, string> = {
  note: "Note",
  interview: "Interview",
  evidence: "Evidence",
  status_change: "Status change",
  outcome: "Outcome",
};

const when = (iso: string) => new Date(iso).toLocaleString();

export function CaseDetailPage() {
  const { id = "" } = useParams();
  const qc = useQueryClient();
  const me = useCurrentUser();
  const kase = useQuery({ queryKey: ["case", id], queryFn: () => get<Case>(`/cases/${id}`), enabled: id !== "" });
  const entries = useQuery({
    queryKey: ["case-entries", id],
    queryFn: () => get<CaseEntry[]>(`/cases/${id}/entries`),
    enabled: id !== "",
  });
  const parties = useQuery({
    queryKey: ["case-parties", id],
    queryFn: () => get<CaseParty[]>(`/cases/${id}/parties`),
    enabled: id !== "",
  });
  // People who may be assigned to a case. Names for assignees and entry authors come from this list.
  const assignees = useQuery({ queryKey: ["case-assignees"], queryFn: () => get<CaseAssignee[]>("/cases/assignees") });
  // Workers may be refused to some case handlers; the party form then takes a free-text name only.
  const workers = useQuery({ queryKey: ["workers"], queryFn: () => get<Worker[]>("/workers") });

  const [status, setStatus] = useState<CaseStatus | "">("");
  const [outcome, setOutcome] = useState("");
  const [assigned, setAssigned] = useState<string[] | null>(null);

  const [entryKind, setEntryKind] = useState("note");
  const [entryBody, setEntryBody] = useState("");
  const [evidenceFile, setEvidenceFile] = useState<File | null>(null);

  const [partyWorker, setPartyWorker] = useState("");
  const [partyName, setPartyName] = useState("");
  const [partyRole, setPartyRole] = useState<CasePartyRole>("witness");

  const refresh = () => {
    qc.invalidateQueries({ queryKey: ["case", id] });
    qc.invalidateQueries({ queryKey: ["case-entries", id] });
    qc.invalidateQueries({ queryKey: ["case-parties", id] });
    qc.invalidateQueries({ queryKey: ["cases"] });
  };

  const update = useMutation({
    mutationFn: (body: UpdateCase) => patch<Case>(`/cases/${id}`, body),
    onSuccess: () => {
      setStatus("");
      setOutcome("");
      setAssigned(null);
      refresh();
    },
  });

  const addEntry = useMutation({
    mutationFn: async (input: { kind: string; body: string; file: File | null }) => {
      let documentId: string | null = null;
      if (input.file) {
        const doc: NewWorkerDocument = {
          worker_id: null,
          category: "other",
          title: `Evidence for ${kase.data?.number ?? id}`,
          filename: input.file.name,
          content_type: input.file.type,
          content_base64: await readFileBase64(input.file),
          expires_on: null,
          confidential: true,
        };
        documentId = (await post<WorkerDocument>("/documents", doc)).id;
      }
      const body: NewCaseEntry = { kind: input.kind, body: input.body, document_id: documentId };
      return post<CaseEntry>(`/cases/${id}/entries`, body);
    },
    onSuccess: () => {
      setEntryBody("");
      setEvidenceFile(null);
      refresh();
    },
  });

  const addParty = useMutation({
    mutationFn: (body: NewCaseParty) => post<unknown>(`/cases/${id}/parties`, body),
    onSuccess: () => {
      setPartyWorker("");
      setPartyName("");
      refresh();
    },
  });

  if (id === "") return null;

  const roles = me.data?.roles ?? [];
  const canWrite = roles.some((r) => CASE_ROLES.includes(r));
  const canUpload = roles.some((r) => DOCUMENT_ROLES.includes(r));
  const c = kase.data;
  const nameOf = (uid: string) => assignees.data?.find((u) => u.id === uid)?.display_name ?? "—";
  const workerName = (wid: string | null) => {
    const w = workers.data?.find((x) => x.id === wid);
    return w ? (w.preferred_name || `${w.legal_first_name} ${w.legal_last_name}`) : "Worker";
  };
  const partyLabel = (p: CaseParty) => (p.worker_id ? workerName(p.worker_id) : p.name ?? "—");
  const current = assigned ?? c?.assigned_user_ids ?? [];
  const failure = update.error ?? addEntry.error ?? addParty.error ?? kase.error ?? entries.error;
  const forbidden = kase.error instanceof ApiError && kase.error.status === 403;
  const canEntry = entryBody.trim() !== "" && (entryKind !== "evidence" || (evidenceFile !== null && evidenceFile.size <= MAX_BYTES));
  const canParty = partyWorker !== "" || partyName.trim() !== "";

  return (
    <>
      <p><Link to="/cases">← All cases</Link></p>
      <PageHeader title={c ? `${c.number}: ${c.title}` : "HR case"} />
      <ErrorBanner error={failure ? errorText(failure) : forbidden ? "This case is not available to your account." : null} />

      {c && (
        <>
          <div className="card">
            <dl className="facts">
              <dt>Type</dt>
              <dd>{CASE_TYPE_LABELS[c.case_type]}</dd>
              <dt>Status</dt>
              <dd>{CASE_STATUS_LABELS[c.status]}</dd>
              <dt>Opened</dt>
              <dd>{c.opened_on}</dd>
              <dt>Closed</dt>
              <dd>{c.closed_on ?? "—"}</dd>
              <dt>How it was raised</dt>
              <dd>{INTAKE_LABELS[c.intake_channel] ?? c.intake_channel}</dd>
              <dt>Summary</dt>
              <dd><span className="pre-wrap">{c.summary}</span></dd>
              <dt>Outcome</dt>
              <dd>{c.outcome ? <span className="pre-wrap">{c.outcome}</span> : "—"}</dd>
              <dt>Assigned to</dt>
              <dd>{c.assigned_user_ids.length === 0 ? "Nobody yet" : c.assigned_user_ids.map(nameOf).join(", ")}</dd>
            </dl>
          </div>

          {canWrite && c.status !== "closed" && (
            <div className="card">
              <h2>Status</h2>
              <form
                className="form"
                onSubmit={(e) => {
                  e.preventDefault();
                  if (status === "") return;
                  const body: UpdateCase = { status };
                  if (outcome.trim() !== "") body.outcome = outcome.trim();
                  update.mutate(body);
                }}
              >
                <div className="row">
                  <Field label="Status">
                    <select value={status || c.status} onChange={(e) => setStatus(e.target.value as CaseStatus)}>
                      {(Object.keys(CASE_STATUS_LABELS) as CaseStatus[]).map((s) => (
                        <option key={s} value={s}>{CASE_STATUS_LABELS[s]}</option>
                      ))}
                    </select>
                  </Field>
                </div>
                {status === "closed" && (
                  <Field label="Outcome (required to close)">
                    <textarea rows={3} value={outcome} onChange={(e) => setOutcome(e.target.value)} />
                  </Field>
                )}
                <button type="submit" disabled={update.isPending || status === "" || (status === "closed" && outcome.trim() === "")}>
                  Update status
                </button>
              </form>
            </div>
          )}

          {canWrite && (
            <div className="card">
              <h2>Assignment</h2>
              <form
                className="form"
                onSubmit={(e) => {
                  e.preventDefault();
                  update.mutate({ assigned_user_ids: current });
                }}
              >
                <fieldset className="checks">
                  <legend>Assigned investigators</legend>
                  {(assignees.data ?? []).map((u) => (
                    <label key={u.id} className="field check">
                      <input
                        type="checkbox"
                        checked={current.includes(u.id)}
                        onChange={(e) =>
                          setAssigned(e.target.checked ? [...current, u.id] : current.filter((x) => x !== u.id))
                        }
                      />
                      <span>{u.display_name}</span>
                    </label>
                  ))}
                </fieldset>
                <button type="submit" disabled={update.isPending || assigned === null}>Save assignment</button>
              </form>
            </div>
          )}

          <div className="card">
            <h2>Timeline</h2>
            <Table
              rows={entries.data ?? []}
              empty="No entries yet."
              columns={[
                { header: "When", cell: (en: CaseEntry) => when(en.at) },
                { header: "Kind", cell: (en: CaseEntry) => ENTRY_LABELS[en.kind] ?? en.kind },
                { header: "By", cell: (en: CaseEntry) => nameOf(en.author_user_id) },
                {
                  header: "Entry",
                  cell: (en: CaseEntry) => (
                    <>
                      <span className="pre-wrap">{en.body}</span>
                      {en.document_id && <small className="muted"><br />Document attached</small>}
                    </>
                  ),
                },
              ]}
            />

            {canWrite && (
              <form
                className="form"
                style={{ marginTop: 12 }}
                onSubmit={(e) => {
                  e.preventDefault();
                  if (!canEntry) return;
                  addEntry.mutate({ kind: entryKind, body: entryBody.trim(), file: entryKind === "evidence" ? evidenceFile : null });
                }}
              >
                <div className="row">
                  <Field label="Entry type">
                    <select value={entryKind} onChange={(e) => setEntryKind(e.target.value)}>
                      <option value="note">Note</option>
                      <option value="interview">Interview</option>
                      {canUpload && <option value="evidence">Evidence</option>}
                    </select>
                  </Field>
                </div>
                <Field label="Details">
                  <textarea rows={3} value={entryBody} onChange={(e) => setEntryBody(e.target.value)} />
                </Field>
                {entryKind === "evidence" && (
                  <Field label="Evidence file (up to 10 MB)" error={evidenceFile && evidenceFile.size > MAX_BYTES ? "The file must be at most 10 MB." : undefined}>
                    <input type="file" onChange={(e) => setEvidenceFile(e.target.files?.[0] ?? null)} />
                  </Field>
                )}
                <button type="submit" disabled={addEntry.isPending || !canEntry}>Add to timeline</button>
              </form>
            )}
          </div>

          <div className="card">
            <h2>Parties</h2>
            <Table
              rows={parties.data ?? []}
              empty="No parties added yet."
              columns={[
                { header: "Name", cell: (p: CaseParty) => partyLabel(p) },
                { header: "Role", cell: (p: CaseParty) => PARTY_LABELS[p.role] ?? p.role },
              ]}
            />
            {canWrite && (
              <form
                className="form"
                onSubmit={(e) => {
                  e.preventDefault();
                  if (!canParty) return;
                  addParty.mutate(
                    partyWorker !== ""
                      ? { worker_id: partyWorker, name: null, role: partyRole }
                      : { worker_id: null, name: partyName.trim(), role: partyRole },
                  );
                }}
              >
                <div className="row">
                  <Field label="Role">
                    <select value={partyRole} onChange={(e) => setPartyRole(e.target.value as CasePartyRole)}>
                      {(Object.keys(PARTY_LABELS) as CasePartyRole[]).map((r) => (
                        <option key={r} value={r}>{PARTY_LABELS[r]}</option>
                      ))}
                    </select>
                  </Field>
                  {workers.data ? (
                    <Field label="Worker">
                      <select value={partyWorker} onChange={(e) => setPartyWorker(e.target.value)}>
                        <option value="">Not a worker (enter a name)</option>
                        {workers.data.map((w) => (
                          <option key={w.id} value={w.id}>{w.preferred_name || `${w.legal_first_name} ${w.legal_last_name}`}</option>
                        ))}
                      </select>
                    </Field>
                  ) : null}
                  {partyWorker === "" && (
                    <Field label="Name">
                      <input value={partyName} onChange={(e) => setPartyName(e.target.value)} />
                    </Field>
                  )}
                </div>
                <button type="submit" disabled={addParty.isPending || !canParty}>Add party</button>
              </form>
            )}
          </div>
        </>
      )}
    </>
  );
}
