/** Offboarding (WP-505): every open offboarding with its checklist progress. Progress comes from each worker's
 * offboarding detail, since the list endpoint returns offboardings without their tasks. */
import { Link } from "react-router-dom";
import { useQueries, useQuery } from "@tanstack/react-query";
import { ApiError, get } from "../lib/api";
import type { Offboarding, OffboardingDetail, Worker } from "../lib/types";
import { Alert, ErrorBanner, PageHeader, Table } from "../components/ui";
import { errorText } from "../components/TimeOffPanel";
import { SEPARATION_LABELS } from "../components/OffboardingPanel";
import { workerName } from "./WorkersPage";

/** Done or waived tasks out of all tasks, e.g. "3 of 5". */
function progressOf(detail: OffboardingDetail | undefined): string {
  if (!detail) return "—";
  const finished = detail.tasks.filter((t) => t.status !== "open").length;
  return `${finished} of ${detail.tasks.length}`;
}

export function OffboardingListPage() {
  const list = useQuery({ queryKey: ["offboarding-list"], queryFn: () => get<Offboarding[]>("/offboarding?status=open") });
  const workers = useQuery({ queryKey: ["workers"], queryFn: () => get<Worker[]>("/workers") });

  const workerIds = [...new Set((list.data ?? []).map((o) => o.worker_id))];
  const details = useQueries({
    queries: workerIds.map((wid) => ({
      queryKey: ["offboarding", wid],
      queryFn: () => get<OffboardingDetail[]>(`/workers/${wid}/offboarding`),
    })),
  });

  // Each worker's open offboarding detail, keyed by offboarding id, so the row can show its tasks.
  const detailById = new Map<string, OffboardingDetail>();
  details.forEach((d) => d.data?.forEach((det) => detailById.set(det.id, det)));

  const nameOf = (id: string) => {
    const w = workers.data?.find((x) => x.id === id);
    return w ? workerName(w) : id;
  };

  const forbidden = list.error instanceof ApiError && list.error.status === 403;
  const failure = list.error ?? workers.error;

  return (
    <>
      <PageHeader title="Offboarding" description="Open separations and their checklist progress." />
      {forbidden ? (
        <Alert tone="danger">Offboarding is available to owners and HR admins only.</Alert>
      ) : (
        <>
          <ErrorBanner error={failure ? errorText(failure) : null} />
          <Table
            rows={list.data ?? []}
            empty="No offboardings are open."
            columns={[
              {
                header: "Worker",
                cell: (o: Offboarding) => <Link to={`/workers/${o.worker_id}`}>{nameOf(o.worker_id)}</Link>,
              },
              { header: "Separation", cell: (o: Offboarding) => SEPARATION_LABELS[o.separation] },
              { header: "Last day", cell: (o: Offboarding) => o.last_day },
              { header: "Progress", cell: (o: Offboarding) => progressOf(detailById.get(o.id)) },
              { header: "Started", cell: (o: Offboarding) => new Date(o.created_at).toLocaleDateString() },
            ]}
          />
        </>
      )}
    </>
  );
}
