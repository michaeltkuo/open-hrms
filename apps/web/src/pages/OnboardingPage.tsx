/** Onboarding: every open checklist with progress, overdue count and a link to the worker. Built by WP-215. */
import { useQuery } from "@tanstack/react-query";
import { Link } from "react-router-dom";
import { get } from "../lib/api";
import type { OnboardingChecklistSummary } from "../lib/types";
import { ErrorBanner, PageHeader, Table } from "../components/ui";

export function OnboardingPage() {
  const list = useQuery({ queryKey: ["onboarding"], queryFn: () => get<OnboardingChecklistSummary[]>("/onboarding") });
  const rows = list.data ?? [];
  const overdueTotal = rows.reduce((n, r) => n + r.overdue, 0);

  return (
    <>
      <PageHeader title="Onboarding" />
      <ErrorBanner error={list.error} />
      {overdueTotal > 0 && (
        <div className="banner warn">
          {overdueTotal} overdue required task{overdueTotal === 1 ? "" : "s"} across open checklists.
        </div>
      )}
      <Table
        rows={rows}
        empty="No open onboarding checklists. Start one from a worker's page."
        columns={[
          { header: "Worker", cell: (r) => <Link to={`/workers/${r.worker_id}`}>{r.worker_name}</Link> },
          { header: "Start date", cell: (r) => r.start_date },
          { header: "Status", cell: (r) => r.status },
          {
            header: "Progress",
            cell: (r) => (
              <span style={{ display: "inline-flex", alignItems: "center", gap: 8 }}>
                <progress max={Math.max(r.total, 1)} value={r.done} aria-label={`${r.done} of ${r.total} tasks done`} />
                {`${r.done}/${r.total}`}
              </span>
            ),
          },
          {
            header: "Overdue",
            cell: (r) => (
              <span style={r.overdue > 0 ? { color: "var(--danger, #b42318)", fontWeight: 600 } : undefined}>{r.overdue}</span>
            ),
          },
        ]}
      />
    </>
  );
}
