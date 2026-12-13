/** My timesheet (WP-313): the current pay period's days and totals, with comments and Submit. */
import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { get, post } from "../lib/api";
import type { Minutes, TimesheetView } from "../lib/types";
import { Send } from "lucide-react";
import {
  Alert,
  Button,
  DescriptionList,
  EmptyState,
  ErrorBanner,
  Field,
  PageHeader,
  Section,
  StatusBadge,
  Table,
} from "../components/ui";

/** Longest allowed timesheet comment, in characters (server limit). */
const COMMENT_MAX = 1000;

const hours = (m: Minutes) => (m / 60).toFixed(2);
const fmtDate = (iso: string) =>
  new Date(`${iso}T00:00:00`).toLocaleDateString([], { month: "short", day: "numeric", year: "numeric" });
const fmtWhen = (iso: string) =>
  new Date(iso).toLocaleString([], { month: "short", day: "numeric", hour: "numeric", minute: "2-digit" });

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
      <PageHeader title="My timesheet" back={{ to: "/me", label: "My home" }} />
      <ErrorBanner error={act.error ?? sheet.error} />

      {sheet.isPending && <p className="muted">Loading…</p>}

      {view && timesheetId && (
        <>
          <Section
            title={`Pay period ${fmtDate(view.period.start_date)} to ${fmtDate(view.period.end_date)}`}
            action={<StatusBadge status={view.timesheet.status} />}
          >
            <DescriptionList
              layout="grid"
              items={[
                ["Total hours", <strong key="t">{hours(view.total)}</strong>],
                ["Pay date", fmtDate(view.period.pay_date)],
                ...(view.timesheet.submitted_at
                  ? ([["Submitted", fmtWhen(view.timesheet.submitted_at)]] as [string, string][])
                  : []),
              ]}
            />
            {view.exceptions > 0 && (
              <div className="mt-4">
                <Alert tone="warning">{view.exceptions} item(s) flagged for review.</Alert>
              </div>
            )}
            {view.timesheet.status === "draft" && (
              <div className="form-actions mt-4">
                <Button
                  className="big"
                  icon={Send}
                  disabled={act.isPending}
                  onClick={() => act.mutate({ path: `/timesheets/${timesheetId}/submit`, body: {} })}
                >
                  Submit timesheet
                </Button>
              </div>
            )}
          </Section>

          <div className="grid-2 mt-6">
            <Section title="Days">
              <Table
                rows={view.days}
                empty="No hours recorded this period."
                columns={[
                  { header: "Date", cell: ([d]: [string, Minutes]) => fmtDate(d) },
                  { header: "Hours", align: "right", cell: ([, m]: [string, Minutes]) => hours(m) },
                ]}
              />
            </Section>

            <Section title="Weeks">
              <Table
                rows={view.weeks}
                empty="No hours recorded this period."
                columns={[
                  { header: "Week starting", cell: ([d]: [string, Minutes]) => fmtDate(d) },
                  { header: "Hours", align: "right", cell: ([, m]: [string, Minutes]) => hours(m) },
                ]}
              />
            </Section>
          </div>

          <Section title="Comments" className="mt-6">
            {view.timesheet.comments.length === 0 ? (
              <EmptyState compact>No comments yet.</EmptyState>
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
                <div className="form-actions">
                  <Button type="submit" variant="secondary" disabled={act.isPending || !commentValid}>
                    Add comment
                  </Button>
                </div>
              </form>
            )}
          </Section>
        </>
      )}
    </div>
  );
}
