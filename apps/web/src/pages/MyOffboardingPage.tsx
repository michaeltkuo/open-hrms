/** My offboarding: my tasks (return equipment, final forms) and their status. Built by WP-513. */
import { useQuery } from "@tanstack/react-query";
import { get } from "../lib/api";
import type { OffboardingStatus, OffboardingTaskStatus, WorkerOffboarding } from "../lib/types";
import { LogOut } from "lucide-react";
import { EmptyState, ErrorBanner, PageHeader, StatusBadge } from "../components/ui";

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
      <PageHeader title="My offboarding" back={{ to: "/me", label: "My home" }} />
      <ErrorBanner error={offboarding.error} />
      {offboarding.isPending && <p className="muted">Loading offboarding…</p>}
      {offboarding.data && rows.length === 0 && (
        <EmptyState icon={LogOut} title="Nothing to do">
          You have no offboarding tasks.
        </EmptyState>
      )}
      {rows.map((o) => (
        <section className="card portal-task" key={o.id}>
          <div className="portal-task-head">
            <h2>Last day {formatDay(o.last_day)}</h2>
            <StatusBadge status={o.status === "open" ? "in_progress" : o.status} label={OFFBOARDING_STATUS[o.status]} />
          </div>
          {o.completed_at && <p className="muted">Completed {formatDay(o.completed_at)}</p>}
          {o.tasks.length === 0 && <EmptyState compact>No tasks assigned to you.</EmptyState>}
          {o.tasks.length > 0 && (
            <ul className="comment-list">
              {o.tasks.map((t) => (
                <li key={t.id}>
                  <div className="spread">
                    <strong>{t.title}</strong>
                    <StatusBadge
                      status={t.status === "open" ? "not_started" : t.status}
                      label={TASK_STATUS[t.status]}
                    />
                  </div>
                  {(t.due_on || (t.status === "done" && t.completed_at)) && (
                    <span className="muted small">
                      {t.due_on && `Due ${formatDay(t.due_on)}`}
                      {t.due_on && t.status === "done" && t.completed_at && " · "}
                      {t.status === "done" && t.completed_at && `Completed ${formatDay(t.completed_at)}`}
                    </span>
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
