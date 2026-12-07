/** Pay run (WP-412): build or rebuild the run, read each worker's totals and expand them to pay lines, review warnings,
 * lock the run (with a confirmation), then export it in a profile's layout or open the printable worksheet.
 * Build and lock need pay manage. Export needs pay manage. The worksheet needs pay read. */
import { useState } from "react";
import { Link, useParams } from "react-router-dom";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { get, post } from "../lib/api";
import type { ExportProfile, PayRun, PayRunDetail, PayRunWorkerDetail, PayRunWorkerTotal, Worker } from "../lib/types";
import { ErrorBanner, PageHeader, Table } from "../components/ui";
import { can, fmtHours, fmtMoney, useMe } from "./TimeEntriesPage";
import { workerName } from "./WorkersPage";
import { fetchFile, labelOf, periodLabel, saveBlob, usePayPeriodIndex } from "./PayRunsPage";

/** Pay lines for one worker in this run, shown under the totals table. */
function WorkerLines({ runId, workerId, name }: { runId: string; workerId: string; name: string }) {
  const lines = useQuery({
    queryKey: ["pay-run-worker", runId, workerId],
    queryFn: () => get<PayRunWorkerDetail>(`/pay-runs/${runId}/workers/${workerId}`),
  });
  return (
    <section className="card">
      <h3>{name}</h3>
      <ErrorBanner error={lines.error} />
      {lines.isLoading ? (
        <p className="muted">Loading…</p>
      ) : (
        <Table
          rows={lines.data?.lines ?? []}
          empty="This worker has no pay lines in this run."
          columns={[
            {
              header: "Earning",
              cell: (l) => (
                <>
                  {labelOf(l.earning)}
                  <br />
                  <small className="muted">{l.explanation}</small>
                </>
              ),
            },
            { header: "Hours / units", cell: (l) => (l.minutes !== null ? fmtHours(l.minutes) : (l.quantity ?? "—")) },
            {
              header: "Rate",
              cell: (l) =>
                l.rate === null ? "—" : `${fmtMoney(l.rate)}${l.minutes !== null ? "/hr" : "/unit"}`,
            },
            { header: "Amount", cell: (l) => fmtMoney(l.amount) },
            { header: "Source", cell: (l) => (l.source_ids.length === 0 ? "—" : `${l.source_ids.length} item(s)`) },
          ]}
        />
      )}
    </section>
  );
}

export function PayRunDetailPage() {
  const { id = "" } = useParams();
  const qc = useQueryClient();
  const me = useMe();
  const canManage = can(me.data, "payManage");
  const canRead = can(me.data, "payRead");

  const [expanded, setExpanded] = useState<Set<string>>(new Set());
  const [profileId, setProfileId] = useState("");
  const [notice, setNotice] = useState<string | null>(null);

  const detail = useQuery({
    queryKey: ["pay-run", id],
    queryFn: () => get<PayRunDetail>(`/pay-runs/${id}`),
    enabled: id !== "" && canRead,
  });
  const workers = useQuery({ queryKey: ["workers"], queryFn: () => get<Worker[]>("/workers"), enabled: canRead });
  const profiles = useQuery({
    queryKey: ["export-profiles"],
    queryFn: () => get<ExportProfile[]>("/export-profiles"),
    enabled: canManage,
  });
  const index = usePayPeriodIndex(canRead);

  const run = detail.data;
  const isLocked = run !== undefined && (run.status === "locked" || run.status === "exported");
  const selectedProfile = profileId || profiles.data?.[0]?.id || "";

  const nameOf = (workerId: string) => {
    const w = workers.data?.find((x) => x.id === workerId);
    return w ? workerName(w) : workerId;
  };

  const refresh = () => {
    qc.invalidateQueries({ queryKey: ["pay-run", id] });
    qc.invalidateQueries({ queryKey: ["pay-runs"] });
  };

  const build = useMutation({
    mutationFn: () => post<PayRunDetail>(`/pay-runs/${id}/build`, {}),
    onSuccess: (d) => {
      setNotice(null);
      qc.setQueryData(["pay-run", id], d);
      qc.invalidateQueries({ queryKey: ["pay-runs"] });
    },
  });
  const lock = useMutation({
    mutationFn: () => post<PayRun>(`/pay-runs/${id}/lock`, {}),
    onSuccess: () => {
      setNotice("Pay run locked. Time and inputs in it are now closed.");
      refresh();
    },
  });
  const exportRun = useMutation({
    mutationFn: () => fetchFile(`/pay-runs/${id}/export?profile_id=${selectedProfile}`, "pay-run-export.csv"),
    onSuccess: ({ blob, filename }) => {
      saveBlob(blob, filename);
      refresh();
    },
  });
  const worksheet = useMutation({
    mutationFn: async () => {
      // Open the tab first, while the click still counts as user input, then point it at the fetched HTML.
      const win = window.open("", "_blank");
      try {
        const { blob } = await fetchFile(`/pay-runs/${id}/worksheet`, "worksheet.html");
        const url = URL.createObjectURL(blob);
        if (win) win.location.href = url;
        else window.open(url, "_blank");
        setTimeout(() => URL.revokeObjectURL(url), 60000);
      } catch (e) {
        win?.close();
        throw e;
      }
    },
  });

  const toggle = (workerId: string) =>
    setExpanded((prev) => {
      const next = new Set(prev);
      if (next.has(workerId)) next.delete(workerId);
      else next.add(workerId);
      return next;
    });

  const period = index.byId.get(run?.pay_period_id ?? "");
  const warnings = (run?.workers ?? []).flatMap((w: PayRunWorkerTotal) => w.warnings.map((text) => ({ worker: nameOf(w.worker_id), text })));
  const failure = build.error ?? lock.error ?? exportRun.error ?? worksheet.error;

  return (
    <>
      <PageHeader
        title={period ? `Pay run · ${periodLabel(period)}` : "Pay run"}
        action={<Link to="/pay-runs">All pay runs</Link>}
      />
      <ErrorBanner error={detail.error ?? index.error ?? failure} />
      {notice && <div className="banner ok">{notice}</div>}

      {run && (
        <dl className="card">
          <dt>Status</dt>
          <dd>{labelOf(run.status)}</dd>
          <dt>Workers</dt>
          <dd>{run.worker_count}</dd>
          <dt>Gross</dt>
          <dd>{fmtMoney(run.gross_total)}</dd>
          {run.locked_at && (
            <>
              <dt>Locked</dt>
              <dd>{new Date(run.locked_at).toLocaleString()}</dd>
            </>
          )}
          {run.notes && (
            <>
              <dt>Notes</dt>
              <dd>{run.notes}</dd>
            </>
          )}
        </dl>
      )}

      {run && canManage && run.status !== "locked" && run.status !== "exported" && (
        <div className="row">
          <button onClick={() => build.mutate()} disabled={build.isPending || lock.isPending}>
            {run.status === "draft" ? "Build" : "Rebuild"}
          </button>
          {run.status === "review" && (
            <button
              disabled={lock.isPending}
              onClick={() => {
                if (window.confirm("Lock this pay run? Its time and inputs are consumed and the period is closed. This cannot be undone.")) {
                  lock.mutate();
                }
              }}
            >
              Lock
            </button>
          )}
        </div>
      )}

      {run && isLocked && (
        <div className="row">
          {canManage && (
            <>
              <label className="field">
                <span>Export profile</span>
                <select value={selectedProfile} onChange={(e) => setProfileId(e.target.value)}>
                  {(profiles.data ?? []).map((p) => (
                    <option key={p.id} value={p.id}>{p.name}</option>
                  ))}
                </select>
              </label>
              <button onClick={() => exportRun.mutate()} disabled={selectedProfile === "" || exportRun.isPending}>
                Export
              </button>
            </>
          )}
          {canRead && (
            <button className="link" onClick={() => worksheet.mutate()} disabled={worksheet.isPending}>
              Worksheet
            </button>
          )}
        </div>
      )}
      {run && isLocked && run.status === "exported" && <p className="muted">Exported. Exporting again downloads the file again.</p>}

      {warnings.length > 0 && (
        <div className="banner warning">
          Warnings
          <ul>
            {warnings.map((w, i) => (
              <li key={i}>
                {w.worker}: {w.text}
              </li>
            ))}
          </ul>
        </div>
      )}

      {detail.isLoading ? (
        <p className="muted">Loading…</p>
      ) : (
        <Table<PayRunWorkerTotal>
          rows={run?.workers ?? []}
          empty="Nothing is in this run yet. Build it to collect the period's time and inputs."
          columns={[
            { header: "Worker", cell: (w) => nameOf(w.worker_id) },
            { header: "Type", cell: (w) => labelOf(w.worker_type) },
            { header: "Hours", cell: (w) => fmtHours(w.worked_minutes) },
            { header: "Gross", cell: (w) => fmtMoney(w.gross) },
            { header: "Warnings", cell: (w) => w.warnings.length },
            {
              header: "Lines",
              cell: (w) => (
                <button className="link" onClick={() => toggle(w.worker_id)}>
                  {expanded.has(w.worker_id) ? "Hide" : "Show"}
                </button>
              ),
            },
          ]}
        />
      )}

      {run &&
        (run.workers ?? [])
          .filter((w) => expanded.has(w.worker_id))
          .map((w) => <WorkerLines key={w.worker_id} runId={id} workerId={w.worker_id} name={nameOf(w.worker_id)} />)}
    </>
  );
}
