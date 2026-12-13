/** Work logs (WP-312): contractor work logs by status (submitted by default). Reviewers approve a submitted log or
 * reject it with a note. Hours show as decimal hours and amounts as dollars. */
import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { get, post } from "../lib/api";
import type { Uuid, WorkLog, WorkLogStatus, Worker } from "../lib/types";
import { ErrorBanner, Field, FilterBar, PageHeader, StatusBadge, Table } from "../components/ui";
import { workerName } from "./WorkersPage";
import { can, fmtDay, fmtHours, fmtMoney, useMe } from "./TimeEntriesPage";

const FILTERS: { value: WorkLogStatus | "all"; label: string }[] = [
  { value: "submitted", label: "Pending" },
  { value: "approved", label: "Approved" },
  { value: "rejected", label: "Rejected" },
  { value: "paid", label: "Paid" },
  { value: "all", label: "All" },
];

export function WorkLogsPage() {
  const qc = useQueryClient();
  const me = useMe();
  const canManage = can(me.data, "timeManage");
  const [status, setStatus] = useState<WorkLogStatus | "all">("submitted");

  const logs = useQuery({
    queryKey: ["work-logs", status],
    queryFn: () => get<WorkLog[]>(status === "all" ? "/work-logs" : `/work-logs?status=${status}`),
  });
  const workers = useQuery({ queryKey: ["workers"], queryFn: () => get<Worker[]>("/workers") });

  const nameOf = (id: Uuid) => {
    const w = workers.data?.find((x) => x.id === id);
    return w ? workerName(w) : "—";
  };

  const decide = useMutation({
    mutationFn: (req: { id: Uuid; decision: "approve" | "reject"; note?: string }) =>
      post<WorkLog>(`/work-logs/${req.id}/${req.decision}`, req.decision === "reject" ? { note: req.note } : {}),
    onSuccess: () => {
      qc.invalidateQueries({ queryKey: ["work-logs"] });
    },
  });

  const reject = (l: WorkLog) => {
    const note = window.prompt("Why is this work log being rejected?");
    if (!note || note.trim() === "") return;
    decide.mutate({ id: l.id, decision: "reject", note: note.trim() });
  };

  return (
    <>
      <PageHeader title="Work logs" description="Contractor work logs waiting for review, approved, or paid." />
      <FilterBar>
        <Field label="Status">
          <select value={status} onChange={(e) => setStatus(e.target.value as WorkLogStatus | "all")}>
            {FILTERS.map((f) => (
              <option key={f.value} value={f.value}>{f.label}</option>
            ))}
          </select>
        </Field>
      </FilterBar>
      <ErrorBanner error={logs.error ?? decide.error} />
      {logs.isLoading ? (
        <p className="muted">Loading…</p>
      ) : (
        <Table<WorkLog>
          rows={logs.data ?? []}
          empty="No work logs match this filter."
          columns={[
            { header: "Contractor", cell: (l) => nameOf(l.worker_id) },
            { header: "Date", cell: (l) => fmtDay(l.work_date) },
            { header: "Description", cell: (l) => l.description },
            { header: "Quantity", align: "right", cell: (l) => l.quantity ?? "—" },
            { header: "Hours", align: "right", cell: (l) => fmtHours(l.minutes) },
            { header: "Amount", align: "right", cell: (l) => fmtMoney(l.amount) },
            {
              header: "Status",
              cell: (l) => (
                <>
                  <StatusBadge status={l.status} label={l.status === "submitted" ? "Pending" : undefined} />
                  {l.decision_note && <small className="muted"><br />{l.decision_note}</small>}
                </>
              ),
            },
            {
              header: "",
              cell: (l) =>
                canManage && l.status === "submitted" ? (
                  <div className="row-actions">
                    <button className="link" disabled={decide.isPending} onClick={() => decide.mutate({ id: l.id, decision: "approve" })}>
                      Approve
                    </button>
                    <button className="link danger" disabled={decide.isPending} onClick={() => reject(l)}>
                      Reject
                    </button>
                  </div>
                ) : null,
            },
          ]}
        />
      )}
    </>
  );
}
