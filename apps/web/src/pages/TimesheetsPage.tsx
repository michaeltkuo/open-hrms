/** Timesheets (WP-312): filter by pay schedule, period and status, check submitted timesheets and approve them in
 * bulk. Each row opens that worker's timesheet for the period. Pay schedules need pay access; without it the
 * page still lists timesheets across all periods. */
import { useState } from "react";
import { Link } from "react-router-dom";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { get, post } from "../lib/api";
import type { BulkResult, PayPeriod, PaySchedule, Timesheet, TimesheetStatus, Uuid, Worker } from "../lib/types";
import { ErrorBanner, PageHeader, Table } from "../components/ui";
import { workerName } from "./WorkersPage";
import { can, fmtDay, useMe } from "./TimeEntriesPage";

const STATUSES: TimesheetStatus[] = ["draft", "submitted", "approved", "locked"];

const periodLabel = (p: PayPeriod) => `${fmtDay(p.start_date)} – ${fmtDay(p.end_date)} (paid ${fmtDay(p.pay_date)})`;

export function TimesheetsPage() {
  const qc = useQueryClient();
  const me = useMe();
  const canManage = can(me.data, "timeManage");
  const canPayRead = can(me.data, "payRead");

  const [scheduleId, setScheduleId] = useState<Uuid | "">("");
  const [periodId, setPeriodId] = useState<Uuid | "">("");
  const [status, setStatus] = useState<TimesheetStatus | "">("");
  const [selected, setSelected] = useState<Set<Uuid>>(new Set());
  const [results, setResults] = useState<BulkResult[] | null>(null);

  // A window around this year, so the period picker covers last year, this year and next.
  const year = new Date().getFullYear();

  const schedules = useQuery({
    queryKey: ["pay-schedules"],
    queryFn: () => get<PaySchedule[]>("/pay-schedules"),
    enabled: canPayRead,
  });
  const periods = useQuery({
    queryKey: ["pay-schedule-periods", scheduleId, year],
    queryFn: () => get<PayPeriod[]>(`/pay-schedules/${scheduleId}/periods?from=${year - 1}-01-01&to=${year + 1}-12-31`),
    enabled: scheduleId !== "" && canPayRead,
  });
  const workers = useQuery({ queryKey: ["workers"], queryFn: () => get<Worker[]>("/workers") });

  const params = new URLSearchParams();
  if (periodId) params.set("period_id", periodId);
  if (status) params.set("status", status);
  const timesheets = useQuery({
    queryKey: ["timesheets", periodId, status],
    queryFn: () => get<Timesheet[]>(`/timesheets${params.toString() ? `?${params.toString()}` : ""}`),
  });

  const nameOf = (id: Uuid) => {
    const w = workers.data?.find((x) => x.id === id);
    return w ? workerName(w) : "—";
  };

  const bulk = useMutation({
    mutationFn: (ids: Uuid[]) => post<BulkResult[]>("/timesheets/bulk-approve", { ids }),
    onSuccess: (r) => {
      setResults(r);
      setSelected(new Set());
      qc.invalidateQueries({ queryKey: ["timesheets"] });
    },
  });

  const toggle = (id: Uuid) =>
    setSelected((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });

  const submitted = (timesheets.data ?? []).filter((t) => t.status === "submitted");
  const failed = results?.filter((r) => !r.ok) ?? [];

  return (
    <>
      <PageHeader title="Timesheets" />
      <div className="row">
        {canPayRead && (
          <>
            <label className="field">
              <span>Pay schedule</span>
              <select
                value={scheduleId}
                onChange={(e) => {
                  setScheduleId(e.target.value);
                  setPeriodId("");
                }}
              >
                <option value="">Choose a schedule</option>
                {(schedules.data ?? []).map((s) => (
                  <option key={s.id} value={s.id}>{s.name}</option>
                ))}
              </select>
            </label>
            <label className="field">
              <span>Pay period</span>
              <select value={periodId} onChange={(e) => setPeriodId(e.target.value)} disabled={scheduleId === ""}>
                <option value="">All periods</option>
                {(periods.data ?? []).map((p) => (
                  <option key={p.id} value={p.id}>{periodLabel(p)}</option>
                ))}
              </select>
            </label>
          </>
        )}
        <label className="field">
          <span>Status</span>
          <select value={status} onChange={(e) => setStatus(e.target.value as TimesheetStatus | "")}>
            <option value="">All statuses</option>
            {STATUSES.map((s) => (
              <option key={s} value={s}>{s}</option>
            ))}
          </select>
        </label>
      </div>
      {canPayRead && scheduleId !== "" && periods.data?.length === 0 && (
        <p className="muted">No periods exist yet for this schedule. Generate them on the Pay schedules page.</p>
      )}

      <ErrorBanner error={schedules.error ?? periods.error ?? timesheets.error ?? bulk.error} />
      {results && (
        <div className={failed.length > 0 ? "banner error" : "banner ok"}>
          Approved {results.length - failed.length} of {results.length}.
          {failed.length > 0 && (
            <>
              {" "}Not approved: {failed.map((f) => f.error ?? f.id).join("; ")}
            </>
          )}
        </div>
      )}

      {canManage && (
        <div className="row">
          <button
            disabled={selected.size === 0 || bulk.isPending}
            onClick={() => bulk.mutate([...selected])}
          >
            Approve selected ({selected.size})
          </button>
          <button className="link" onClick={() => setSelected(new Set(submitted.map((t) => t.id)))} disabled={submitted.length === 0}>
            Select all submitted
          </button>
        </div>
      )}

      {timesheets.isLoading ? (
        <p className="muted">Loading…</p>
      ) : (
        <Table<Timesheet>
          rows={timesheets.data ?? []}
          empty="No timesheets match these filters."
          columns={[
            {
              header: "Select",
              cell: (t) =>
                canManage && t.status === "submitted" ? (
                  <input type="checkbox" checked={selected.has(t.id)} onChange={() => toggle(t.id)} aria-label="Select timesheet" />
                ) : null,
            },
            { header: "Worker", cell: (t) => nameOf(t.worker_id) },
            { header: "Status", cell: (t) => t.status },
            { header: "Submitted", cell: (t) => (t.submitted_at ? new Date(t.submitted_at).toLocaleDateString() : "—") },
            { header: "Approved", cell: (t) => (t.approved_at ? new Date(t.approved_at).toLocaleDateString() : "—") },
            { header: "Comments", cell: (t) => t.comments.length },
            { header: "Open", cell: (t) => <Link to={`/timesheets/${t.worker_id}/${t.pay_period_id}`}>Open</Link> },
          ]}
        />
      )}
    </>
  );
}
