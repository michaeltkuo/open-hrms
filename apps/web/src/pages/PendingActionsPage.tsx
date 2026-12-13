/** Pending agent actions: a person approves or rejects each one. Built by WP-214. */
import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { get, post } from "../lib/api";
import type { PendingAction } from "../lib/types";
import { ErrorBanner, PageHeader, Table, humanize } from "../components/ui";

const formatWhen = (iso: string) => new Date(iso).toLocaleString("en-US");

export function PendingActionsPage() {
  const qc = useQueryClient();
  const pending = useQuery({
    queryKey: ["pending-actions"],
    queryFn: () => get<PendingAction[]>("/pending-actions?status=pending"),
  });
  const [localError, setLocalError] = useState<string | null>(null);

  const refresh = () => qc.invalidateQueries({ queryKey: ["pending-actions"] });
  const approve = useMutation({
    mutationFn: (a: PendingAction) => post<PendingAction>(`/pending-actions/${a.id}/approve`, {}),
    onSuccess: refresh,
  });
  const reject = useMutation({
    mutationFn: (v: { action: PendingAction; note: string }) =>
      post<PendingAction>(`/pending-actions/${v.action.id}/reject`, { note: v.note }),
    onSuccess: refresh,
  });

  /** Asks for the required rejection note, then rejects. Cancelling the prompt does nothing. */
  const rejectWithNote = (a: PendingAction) => {
    const note = window.prompt(`Why reject "${a.summary}"? A note is required.`);
    if (note === null) return;
    if (note.trim() === "") {
      setLocalError("A note is required to reject an action.");
      return;
    }
    setLocalError(null);
    reject.mutate({ action: a, note: note.trim() });
  };

  return (
    <>
      <PageHeader title="Pending agent actions" description="Agents propose these changes. Nothing happens until a person approves it." />
      <ErrorBanner error={pending.error ?? approve.error ?? reject.error ?? localError} />
      <Table
        rows={pending.data ?? []}
        empty="No pending actions."
        columns={[
          { header: "Summary", cell: (a) => a.summary },
          { header: "Kind", cell: (a) => humanize(a.kind) },
          { header: "Requested at", cell: (a) => formatWhen(a.created_at) },
          {
            header: "",
            cell: (a) => (
              <div className="row-actions">
                <button className="link" onClick={() => approve.mutate(a)} disabled={approve.isPending || reject.isPending}>
                  Approve
                </button>
                <button className="link danger" onClick={() => rejectWithNote(a)} disabled={approve.isPending || reject.isPending}>
                  Reject
                </button>
              </div>
            ),
          },
        ]}
      />
    </>
  );
}
