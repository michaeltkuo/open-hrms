/** Timesheet detail (WP-312) at /timesheets/:workerId/:periodId: days, entries, weekly totals and comments for one
 * worker and pay period. Reviewers approve (submitted only) or reject with a reason; anyone who may review, or the
 * worker themself, can submit a draft or add a comment. Creating the draft on first read is the API's behaviour. */
import { useState, type FormEvent } from "react";
import { useParams } from "react-router-dom";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, get, post } from "../lib/api";
import type { DateMinutes, Timesheet, TimesheetView, Worker } from "../lib/types";
import { ErrorBanner, PageHeader, Table } from "../components/ui";
import { workerName } from "./WorkersPage";
import { can, fmtDateTime, fmtDay, fmtHours, fmtTime, useMe } from "./TimeEntriesPage";

export function TimesheetDetailPage() {
  const { workerId = "", periodId = "" } = useParams();
  const qc = useQueryClient();
  const me = useMe();
  const canManage = can(me.data, "timeManage");
  const isSelf = me.data?.worker_id === workerId;
  const [comment, setComment] = useState("");

  const view = useQuery({
    queryKey: ["timesheet", workerId, periodId],
    queryFn: () => get<TimesheetView>(`/workers/${workerId}/timesheets/${periodId}`),
    enabled: workerId !== "" && periodId !== "",
  });
  const workers = useQuery({ queryKey: ["workers"], queryFn: () => get<Worker[]>("/workers") });

  const act = useMutation({
    // `body` undefined sends no body (submit and approve take none); otherwise the JSON body is sent.
    mutationFn: (req: { path: string; body?: unknown }) =>
      req.body === undefined ? api<Timesheet>("POST", req.path) : post<Timesheet>(req.path, req.body),
    onSuccess: () => {
      qc.invalidateQueries({ queryKey: ["timesheet", workerId, periodId] });
      qc.invalidateQueries({ queryKey: ["timesheets"] });
    },
  });

  const data = view.data;
  const ts = data?.timesheet;
  const worker = workers.data?.find((w) => w.id === workerId);

  const reject = () => {
    if (!ts) return;
    const text = window.prompt("Why is this timesheet being sent back?");
    if (!text || text.trim() === "") return;
    act.mutate({ path: `/timesheets/${ts.id}/reject`, body: { text: text.trim() } });
  };

  const submitComment = (e: FormEvent) => {
    e.preventDefault();
    if (!ts || comment.trim() === "") return;
    act.mutate({ path: `/timesheets/${ts.id}/comment`, body: { text: comment.trim() } }, { onSuccess: () => setComment("") });
  };

  return (
    <>
      <PageHeader title={`Timesheet: ${worker ? workerName(worker) : workerId}`} />
      <ErrorBanner error={view.error ?? act.error} />
      {view.isLoading && <p className="muted">Loading…</p>}

      {data && ts && (
        <>
          <p className="muted">
            {fmtDay(data.period.start_date)} – {fmtDay(data.period.end_date)} · paid {fmtDay(data.period.pay_date)}
          </p>

          <section className="card">
            <h2>Summary</h2>
            <div className="row">
              <div><span className="muted">Status</span><br />{ts.status}</div>
              <div><span className="muted">Total hours</span><br />{fmtHours(data.total)}</div>
              <div><span className="muted">Exceptions</span><br />{data.exceptions}</div>
              <div><span className="muted">Submitted</span><br />{fmtDateTime(ts.submitted_at)}</div>
            </div>
            <div className="row">
              {(canManage || isSelf) && ts.status === "draft" && (
                <button disabled={act.isPending} onClick={() => act.mutate({ path: `/timesheets/${ts.id}/submit` })}>
                  Submit
                </button>
              )}
              {canManage && ts.status === "submitted" && (
                <>
                  <button disabled={act.isPending} onClick={() => act.mutate({ path: `/timesheets/${ts.id}/approve` })}>
                    Approve
                  </button>
                  <button className="link" disabled={act.isPending} onClick={reject}>
                    Reject
                  </button>
                </>
              )}
            </div>
          </section>

          <section className="card">
            <h2>Days</h2>
            <Table<DateMinutes>
              rows={data.days}
              empty="No hours on this timesheet yet."
              columns={[
                { header: "Date", cell: (d) => fmtDay(d[0]) },
                { header: "Hours", cell: (d) => fmtHours(d[1]) },
              ]}
            />
          </section>

          <section className="card">
            <h2>Weeks</h2>
            <Table<DateMinutes>
              rows={data.weeks}
              empty="No hours in any workweek yet."
              columns={[
                { header: "Week starting (Sunday)", cell: (w) => fmtDay(w[0]) },
                { header: "Hours", cell: (w) => fmtHours(w[1]) },
              ]}
            />
            <p className="muted">The API reports weekly totals only. Regular and overtime hours are not split here.</p>
          </section>

          <section className="card">
            <h2>Entries</h2>
            <Table
              rows={data.entries}
              empty="No time entries in this pay period."
              columns={[
                { header: "Date", cell: (e) => fmtDay(e.entry.work_date) },
                { header: "In", cell: (e) => fmtTime(e.entry.clock_in) },
                { header: "Out", cell: (e) => (e.entry.clock_out ? fmtTime(e.entry.clock_out) : "open") },
                { header: "Hours", cell: (e) => fmtHours(e.worked_minutes) },
                { header: "Source", cell: (e) => e.entry.source },
                { header: "Exceptions", cell: (e) => (e.exceptions.length ? e.exceptions.join(", ") : "—") },
              ]}
            />
          </section>

          <section className="card">
            <h2>Comments</h2>
            {ts.comments.length === 0 ? (
              <p className="muted">No comments yet.</p>
            ) : (
              <ul>
                {ts.comments.map((c, i) => (
                  <li key={i}>
                    <small className="muted">{fmtDateTime(c.at)}</small> {c.text}
                  </li>
                ))}
              </ul>
            )}
            {(canManage || isSelf) && (
              <form className="form" onSubmit={submitComment}>
                <label className="field">
                  <span>Add a comment</span>
                  <textarea rows={3} maxLength={1000} value={comment} onChange={(e) => setComment(e.target.value)} />
                </label>
                <button type="submit" disabled={act.isPending || comment.trim() === ""}>
                  Post comment
                </button>
              </form>
            )}
          </section>
        </>
      )}
    </>
  );
}
