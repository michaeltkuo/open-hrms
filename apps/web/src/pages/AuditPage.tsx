import { useQuery } from "@tanstack/react-query";
import { get } from "../lib/api";
import type { AuditEntry } from "../lib/types";
import { ErrorBanner, PageHeader, Table, humanize } from "../components/ui";

export function AuditPage() {
  const q = useQuery({ queryKey: ["audit"], queryFn: () => get<AuditEntry[]>("/audit?limit=200") });
  return (
    <>
      <PageHeader title="Audit log" description="The latest 200 changes, by people and agents." />
      <ErrorBanner error={q.error} />
      <Table
        rows={q.data ?? []}
        empty="Nothing recorded yet."
        columns={[
          { header: "When", cell: (e) => new Date(e.at).toLocaleString() },
          { header: "Actor", cell: (e) => (e.actor_type === "agent" ? "AI agent" : humanize(e.actor_type)) },
          { header: "Action", cell: (e) => e.action },
          { header: "Record", cell: (e) => humanize(e.entity_type) },
        ]}
      />
    </>
  );
}
