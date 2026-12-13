/** Timesheet detail (WP-312) at /timesheets/:workerId/:periodId: days, entries, weekly totals and comments for one
 * worker and pay period. Reviewers approve (submitted only) or reject with a reason; anyone who may review, or the
 * worker themself, can submit a draft or add a comment. Creating the draft on first read is the API's behaviour. */
import { useState, type FormEvent } from "react";
import { useParams } from "react-router-dom";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, get, post } from "../lib/api";
import type { DateMinutes, Timesheet, TimesheetView, Worker } from "../lib/types";
import { Button, DescriptionList, EmptyState, ErrorBanner, Field, PageHeader, Section, StatusBadge, Table, Tabs, humanize } from "../components/ui";
import { workerName } from "./WorkersPage";
import { EXCEPTION_LABELS, can, fmtDateTime, fmtDay, fmtHours, fmtTime, useMe } from "./TimeEntriesPage";

type Tab = "entries" | "days" | "weeks" | "comments";

export function TimesheetDetailPage() {
  const { workerId = "", periodId = "" } = useParams();
  const qc = useQueryClient();
  const me = useMe();
  const canManage = can(me.data, "timeManage");
  const isSelf = me.data?.worker_id === workerId;
  const [comment, setComment] = useState("");
  const [tab, setTab] = useState<Tab>("entries");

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

  const actions = ts && (
    <>
      {(canManage || isSelf) && ts.status === "draft" && (
        <button disabled={act.isPending} onClick={() => act.mutate({ path: `/timesheets/${ts.id}/submit` })}>
          Submit
        </button>
      )}
      {canManage && ts.status === "submitted" && (
        <>
          <Button variant="secondary" disabled={act.isPending} onClick={reject}>
            Reject
          </Button>
          <button disabled={act.isPending} onClick={() => act.mutate({ path: `/timesheets/${ts.id}/approve` })}>
            Approve
          </button>
        </>
      )}
    </>
  );

  return (
    <>
      <PageHeader
        title={`Timesheet: ${worker ? workerName(worker) : workerId}`}
        back={{ to: "/timesheets", label: "Timesheets" }}
        action={actions}
      />
      <ErrorBanner error={view.error ?? act.error} />
      {view.isLoading && <p className="muted">Loading…</p>}

      {data && ts && (
        <>
          <Section>
            <DescriptionList
              layout="grid"
              items={[
                ["Status", <StatusBadge status={ts.status} />],
                ["Period", `${fmtDay(data.period.start_date)} – ${fmtDay(data.period.end_date)}`],
                ["Pay date", fmtDay(data.period.pay_date)],
                ["Total hours", fmtHours(data.total)],
                ["Exceptions", data.exceptions],
                ["Submitted", fmtDateTime(ts.submitted_at)],
              ]}
            />
          </Section>

          <div className="mt-6">
            <Tabs<Tab>
              label="Timesheet sections"
              value={tab}
              onChange={setTab}
              tabs={[
                { key: "entries", label: "Entries", count: data.entries.length },
                { key: "days", label: "Days", count: data.days.length },
                { key: "weeks", label: "Weeks", count: data.weeks.length },
                { key: "comments", label: "Comments", count: ts.comments.length },
              ]}
            />
          </div>

          {tab === "entries" && (
            <Table
              rows={data.entries}
              empty="No time entries in this pay period."
              columns={[
                { header: "Date", cell: (e) => fmtDay(e.entry.work_date) },
                { header: "In", cell: (e) => fmtTime(e.entry.clock_in) },
                { header: "Out", cell: (e) => (e.entry.clock_out ? fmtTime(e.entry.clock_out) : "open") },
                { header: "Hours", align: "right", cell: (e) => fmtHours(e.worked_minutes) },
                { header: "Source", cell: (e) => humanize(e.entry.source) },
                {
                  header: "Exceptions",
                  cell: (e) => (e.exceptions.length ? e.exceptions.map((x) => EXCEPTION_LABELS[x]).join(", ") : "—"),
                },
              ]}
            />
          )}

          {tab === "days" && (
            <Table<DateMinutes>
              rows={data.days}
              empty="No hours on this timesheet yet."
              columns={[
                { header: "Date", cell: (d) => fmtDay(d[0]) },
                { header: "Hours", align: "right", cell: (d) => fmtHours(d[1]) },
              ]}
            />
          )}

          {tab === "weeks" && (
            <>
              <Table<DateMinutes>
                rows={data.weeks}
                empty="No hours in any workweek yet."
                columns={[
                  { header: "Week starting (Sunday)", cell: (w) => fmtDay(w[0]) },
                  { header: "Hours", align: "right", cell: (w) => fmtHours(w[1]) },
                ]}
              />
              <p className="subtle small mt-2">Weekly totals only. Regular and overtime hours are not split here.</p>
            </>
          )}

          {tab === "comments" && (
            <Section>
              {ts.comments.length === 0 ? (
                <EmptyState compact>No comments yet.</EmptyState>
              ) : (
                <ul className="comment-list">
                  {ts.comments.map((c, i) => (
                    <li key={i}>
                      <small className="muted">{fmtDateTime(c.at)}</small>
                      <p>{c.text}</p>
                    </li>
                  ))}
                </ul>
              )}
              {(canManage || isSelf) && (
                <form className="form" onSubmit={submitComment}>
                  <Field label="Add a comment">
                    <textarea rows={3} maxLength={1000} value={comment} onChange={(e) => setComment(e.target.value)} />
                  </Field>
                  <div className="form-actions">
                    <button type="submit" disabled={act.isPending || comment.trim() === ""}>
                      Post comment
                    </button>
                  </div>
                </form>
              )}
            </Section>
          )}
        </>
      )}
    </>
  );
}
