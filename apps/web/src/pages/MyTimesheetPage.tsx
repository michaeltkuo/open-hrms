/** My timesheet (WP-313): the current pay period's days and totals, with comments and Submit. */
import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { get, post } from "../lib/api";
import type { Minutes, TimesheetView } from "../lib/types";
import { ErrorBanner, Field, PageHeader, Table } from "../components/ui";

/** Longest allowed timesheet comment, in characters (server limit). */
const COMMENT_MAX = 1000;

const hours = (m: Minutes) => (m / 60).toFixed(2);
const fmtDate = (iso: string) => new Date(`${iso}T00:00:00`).toLocaleDateString([], { month: "short", day: "numeric", year: "numeric" });
const fmtWhen = (iso: string) => new Date(iso).toLocaleString([], { month: "short", day: "numeric", hour: "numeric", minute: "2-digit" });
const words = (s: string) => s.replace(/_/g, " ");

export function MyTimesheetPage() {
  const qc = useQueryClient();
  const sheet = useQuery({ queryKey: ["me-timesheet"], queryFn: () => get<TimesheetView>("/me/timesheet") });
  const [text, setText] = useState("");

  const act = useMutation({
    mutationFn: ({ path, body }: { path: string; body: unknown }) => post<unknown>(path, body),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: ["me-timesheet"] });
    },
  });

  const view = sheet.data;
  const timesheetId = view?.timesheet.id;
  const trimmed = text.trim();
  const commentValid = trimmed.length > 0 && trimmed.length <= COMMENT_MAX;

  return (
    <div className="worker-portal">
      <PageHeader title="My timesheet" />
      <ErrorBanner error={act.error ?? sheet.error} />

      {sheet.isPending && <p className="muted">Loading…</p>}

      {view && timesheetId && (
        <>
          <section className="card">
            <h2>
              Pay period {fmtDate(view.period.start_date)} to {fmtDate(view.period.end_date)}
            </h2>
            <p className="muted">
              Status: {words(view.timesheet.status)} · Pay date {fmtDate(view.period.pay_date)}
              {view.timesheet.submitted_at ? ` · Submitted ${fmtWhen(view.timesheet.submitted_at)}` : ""}
            </p>
            <p>
              <strong>Total: {hours(view.total)} hours</strong>
              {view.exceptions > 0 && <span className="muted"> · {view.exceptions} item(s) flagged for review</span>}
            </p>
            {view.timesheet.status === "draft" && (
              <button
                disabled={act.isPending}
                onClick={() => act.mutate({ path: `/timesheets/${timesheetId}/submit`, body: {} })}
              >
                Submit timesheet
              </button>
            )}
          </section>

          <section className="card">
            <h2>Days</h2>
            <Table
              rows={view.days}
              empty="No hours recorded this period."
              columns={[
                { header: "Date", cell: ([d]: [string, Minutes]) => fmtDate(d) },
                { header: "Hours", cell: ([, m]: [string, Minutes]) => hours(m) },
              ]}
            />
          </section>

          <section className="card">
            <h2>Weeks</h2>
            <Table
              rows={view.weeks}
              empty="No hours recorded this period."
              columns={[
                { header: "Week starting", cell: ([d]: [string, Minutes]) => fmtDate(d) },
                { header: "Hours", cell: ([, m]: [string, Minutes]) => hours(m) },
              ]}
            />
          </section>

          <section className="card">
            <h2>Comments</h2>
            {view.timesheet.comments.length === 0 ? (
              <p className="muted">No comments yet.</p>
            ) : (
              <ul className="comment-list">
                {view.timesheet.comments.map((c, i) => (
                  <li key={i}>
                    <small className="muted">{fmtWhen(c.at)}</small>
                    <p>{c.text}</p>
                  </li>
                ))}
              </ul>
            )}
            {view.timesheet.status !== "locked" && (
              <form
                className="form"
                onSubmit={(e) => {
                  e.preventDefault();
                  if (!commentValid) return;
                  act.mutate(
                    { path: `/timesheets/${timesheetId}/comment`, body: { text: trimmed } },
                    { onSuccess: () => setText("") },
                  );
                }}
              >
                <Field label="Add a comment">
                  <textarea rows={3} maxLength={COMMENT_MAX} value={text} onChange={(e) => setText(e.target.value)} />
                </Field>
                <button type="submit" disabled={act.isPending || !commentValid}>
                  Add comment
                </button>
              </form>
            )}
          </section>
        </>
      )}
    </div>
  );
}
