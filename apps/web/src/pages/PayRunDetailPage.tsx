/** Pay run (WP-412): build or rebuild the run, read each worker's totals and expand them to pay lines, review warnings,
 * lock the run (with a confirmation), then export it in a profile's layout or open the printable worksheet.
 * Build and lock need pay manage. Export needs pay manage. The worksheet needs pay read. */
import { useState } from "react";
import { useParams } from "react-router-dom";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { get, post } from "../lib/api";
import type { ExportProfile, PayRun, PayRunDetail, PayRunWorkerDetail, PayRunWorkerTotal, Worker } from "../lib/types";
import { Download, FileText, Lock } from "lucide-react";
import { Alert, Button, DescriptionList, ErrorBanner, Field, PageHeader, Section, StatCard, StatusBadge, Table } from "../components/ui";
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
    <Section title={name}>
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
            { header: "Hours / units", align: "right", cell: (l) => (l.minutes !== null ? fmtHours(l.minutes) : (l.quantity ?? "—")) },
            {
              header: "Rate",
              align: "right",
              cell: (l) =>
                l.rate === null ? "—" : `${fmtMoney(l.rate)}${l.minutes !== null ? "/hr" : "/unit"}`,
            },
            { header: "Amount", align: "right", cell: (l) => fmtMoney(l.amount) },
            { header: "Source", cell: (l) => (l.source_ids.length === 0 ? "—" : `${l.source_ids.length} item(s)`) },
          ]}
        />
      )}
    </Section>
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

  const buildButton = run && canManage && !isLocked && (
    <Button
      variant={run.status === "review" ? "secondary" : "primary"}
      onClick={() => build.mutate()}
      disabled={build.isPending || lock.isPending}
    >
      {run.status === "draft" ? "Build" : "Rebuild"}
    </Button>
  );
  const lockButton = run && canManage && run.status === "review" && (
    <Button
      icon={Lock}
      disabled={lock.isPending}
      onClick={() => {
        if (window.confirm("Lock this pay run? Its time and inputs are consumed and the period is closed. This cannot be undone.")) {
          lock.mutate();
        }
      }}
    >
      Lock
    </Button>
  );
  const worksheetButton = run && isLocked && canRead && (
    <Button variant="secondary" icon={FileText} onClick={() => worksheet.mutate()} disabled={worksheet.isPending}>
      Worksheet
    </Button>
  );

  return (
    <>
      <PageHeader
        back={{ to: "/pay-runs", label: "Pay runs" }}
        title={period ? `Pay run · ${periodLabel(period)}` : "Pay run"}
        action={
          buildButton || lockButton || worksheetButton ? (
            <>
              {buildButton}
              {lockButton}
              {worksheetButton}
            </>
          ) : undefined
        }
      />
      <ErrorBanner error={detail.error ?? index.error ?? failure} />
      {notice && <Alert tone="success">{notice}</Alert>}

      {run && (
        <>
          <div className="stats">
            <StatCard label="Status" value={<StatusBadge status={run.status} />} />
            <StatCard label="Workers" value={run.worker_count} />
            <StatCard label="Gross" value={fmtMoney(run.gross_total)} />
            <StatCard label="Warnings" value={warnings.length} tone={warnings.length > 0 ? "warning" : undefined} />
          </div>
          {(run.locked_at || run.notes) && (
            <Section>
              <DescriptionList
                layout="grid"
                items={[
                  ...(run.locked_at ? ([["Locked", new Date(run.locked_at).toLocaleString()]] as [string, string][]) : []),
                  ...(run.notes ? ([["Notes", run.notes]] as [string, string][]) : []),
                ]}
              />
            </Section>
          )}
        </>
      )}

      {run && isLocked && canManage && (
        <Section
          title="Export"
          description={run.status === "exported" ? "Exported. Exporting again downloads the file again." : "Download the run in an export profile's layout."}
        >
          <div className="filter-bar">
            <Field label="Export profile">
              <select value={selectedProfile} onChange={(e) => setProfileId(e.target.value)}>
                {(profiles.data ?? []).map((p) => (
                  <option key={p.id} value={p.id}>{p.name}</option>
                ))}
              </select>
            </Field>
            <Button icon={Download} onClick={() => exportRun.mutate()} disabled={selectedProfile === "" || exportRun.isPending}>
              Export
            </Button>
          </div>
        </Section>
      )}

      {warnings.length > 0 && (
        <div className="mt-4">
          <Alert tone="warning" title="Warnings">
            <ul>
              {warnings.map((w, i) => (
                <li key={i}>
                  {w.worker}: {w.text}
                </li>
              ))}
            </ul>
          </Alert>
        </div>
      )}

      <Section title="Workers">
        {detail.isLoading ? (
          <p className="muted">Loading…</p>
        ) : (
          <Table<PayRunWorkerTotal>
            rows={run?.workers ?? []}
            empty="Nothing is in this run yet. Build it to collect the period's time and inputs."
            columns={[
              { header: "Worker", cell: (w) => nameOf(w.worker_id) },
              { header: "Type", cell: (w) => labelOf(w.worker_type) },
              { header: "Hours", align: "right", cell: (w) => fmtHours(w.worked_minutes) },
              { header: "Gross", align: "right", cell: (w) => fmtMoney(w.gross) },
              { header: "Warnings", align: "right", cell: (w) => w.warnings.length },
              {
                header: "Lines",
                cell: (w) => (
                  <div className="row-actions">
                    <button className="link" onClick={() => toggle(w.worker_id)}>
                      {expanded.has(w.worker_id) ? "Hide" : "Show"}
                    </button>
                  </div>
                ),
              },
            ]}
          />
        )}
      </Section>

      {run &&
        (run.workers ?? [])
          .filter((w) => expanded.has(w.worker_id))
          .map((w) => <WorkerLines key={w.worker_id} runId={id} workerId={w.worker_id} name={nameOf(w.worker_id)} />)}
    </>
  );
}
