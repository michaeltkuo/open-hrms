/** My offboarding: my tasks (return equipment, final forms) and their status. Built by WP-513. */
import { useQuery } from "@tanstack/react-query";
import { get } from "../lib/api";
import type { OffboardingStatus, OffboardingTaskStatus, WorkerOffboarding } from "../lib/types";
import { ErrorBanner, PageHeader } from "../components/ui";

const OFFBOARDING_STATUS: Record<OffboardingStatus, string> = {
  open: "In progress",
  complete: "Complete",
  cancelled: "Cancelled",
};

const TASK_STATUS: Record<OffboardingTaskStatus, string> = {
  open: "To do",
  done: "Done",
  waived: "Not required",
};

/** Dates arrive as "YYYY-MM-DD" (no time zone); parse them as local dates. */
function formatDay(iso: string | null | undefined): string {
  if (!iso) return "";
  const d = new Date(iso.length === 10 ? `${iso}T00:00:00` : iso);
  return d.toLocaleDateString("en-US", { year: "numeric", month: "short", day: "numeric" });
}

export function MyOffboardingPage() {
  const offboarding = useQuery({
    queryKey: ["my-offboarding"],
    queryFn: () => get<WorkerOffboarding[]>("/me/offboarding"),
  });
  const rows = offboarding.data ?? [];

  return (
    <div className="worker-portal">
      <PageHeader title="My offboarding" />
      <ErrorBanner error={offboarding.error} />
      {offboarding.isPending && <p className="muted">Loading offboarding…</p>}
      {offboarding.data && rows.length === 0 && <p className="muted">Nothing to do. You have no offboarding tasks.</p>}
      {rows.map((o) => (
        <section className="card portal-task" key={o.id}>
          <div className="portal-task-head">
            <h2>Last day {formatDay(o.last_day)}</h2>
            <span className="muted">{OFFBOARDING_STATUS[o.status]}</span>
          </div>
          {o.completed_at && <p className="muted">Completed {formatDay(o.completed_at)}</p>}
          {o.tasks.length === 0 && <p className="muted">No tasks assigned to you.</p>}
          {o.tasks.length > 0 && (
            <ul className="comment-list">
              {o.tasks.map((t) => (
                <li key={t.id}>
                  <strong>{t.title}</strong> <span className="muted">· {TASK_STATUS[t.status]}</span>
                  {t.due_on && <span className="muted"> · due {formatDay(t.due_on)}</span>}
                  {t.status === "done" && t.completed_at && (
                    <span className="muted"> · completed {formatDay(t.completed_at)}</span>
                  )}
                  {t.note && <p>{t.note}</p>}
                </li>
              ))}
            </ul>
          )}
        </section>
      ))}
    </div>
  );
}
