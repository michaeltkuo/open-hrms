/** My documents: the files on record for me, with download. Built by WP-216. */
import { useMutation, useQuery } from "@tanstack/react-query";
import { get, getToken } from "../lib/api";
import type { WorkerDocument, Worker } from "../lib/types";
import { Download } from "lucide-react";
import { ErrorBanner, PageHeader, Table, humanize } from "../components/ui";

const formatDate = (iso: string) =>
  new Date(iso).toLocaleDateString("en-US", { year: "numeric", month: "short", day: "numeric" });
const formatDay = (iso: string) =>
  new Date(`${iso}T00:00:00`).toLocaleDateString("en-US", { year: "numeric", month: "short", day: "numeric" });

/** Fetches the bytes with the bearer token (a plain link cannot send it), then saves them. */
async function downloadDocument(doc: WorkerDocument): Promise<void> {
  const token = getToken();
  const res = await fetch(`/api/v1/documents/${doc.id}/content`, {
    headers: token ? { authorization: `Bearer ${token}` } : {},
  });
  if (!res.ok) throw new Error("This document could not be downloaded.");
  const url = URL.createObjectURL(await res.blob());
  const link = document.createElement("a");
  link.href = url;
  link.download = doc.filename;
  document.body.appendChild(link);
  link.click();
  link.remove();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}

export function MyDocumentsPage() {
  const worker = useQuery({ queryKey: ["me-worker"], queryFn: () => get<Worker>("/me/worker") });
  const workerId = worker.data?.id;

  const docs = useQuery({
    queryKey: ["my-documents", workerId],
    queryFn: () => get<WorkerDocument[]>(`/documents?worker_id=${workerId}`),
    enabled: workerId !== undefined,
  });

  const download = useMutation({ mutationFn: downloadDocument });

  return (
    <div className="worker-portal">
      <PageHeader title="My documents" back={{ to: "/me", label: "My home" }} description="Files on record for you." />
      <ErrorBanner error={worker.error ?? docs.error ?? download.error} />
      {docs.isPending && workerId !== undefined && <p className="muted">Loading documents…</p>}
      {docs.data && (
        <Table
          rows={docs.data}
          empty="No documents on file yet."
          columns={[
            { header: "Title", cell: (d) => d.title },
            { header: "Category", cell: (d) => humanize(d.category) },
            { header: "Uploaded", cell: (d) => formatDate(d.created_at) },
            { header: "Expires", cell: (d) => (d.expires_on ? formatDay(d.expires_on) : "") },
            {
              header: "File",
              cell: (d) => (
                <button className="link inline" disabled={download.isPending} onClick={() => download.mutate(d)}>
                  <Download size={14} aria-hidden /> Download {d.filename}
                </button>
              ),
            },
          ]}
        />
      )}
    </div>
  );
}
