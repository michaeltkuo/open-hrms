/** Worker page panel (WP-504): required training standing, completion records with certificates, and verification.
 * Hides itself when the API returns 403. Recording and verifying need `TrainingManage`; uploading the certificate
 * needs `DocumentsWrite` (crates/core/src/auth.rs). */
import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ApiError, api, get, post } from "../lib/api";
import type {
  AccessRole,
  NewTrainingRecord,
  NewWorkerDocument,
  TrainingItem,
  TrainingItemStanding,
  TrainingRecord,
  TrainingStanding,
  WorkerDocument,
} from "../lib/types";
import { Plus } from "lucide-react";
import { Button, Drawer, ErrorBanner, Field, Section, StatusBadge, Table } from "./ui";
import { errorText, useCurrentUser } from "./TimeOffPanel";

const MANAGE_ROLES: AccessRole[] = ["owner", "hr_admin"];
const DOCUMENT_ROLES: AccessRole[] = ["owner", "hr_admin", "payroll_admin"];
const MAX_BYTES = 10 * 1024 * 1024;

const STANDING_LABELS: Record<TrainingStanding, string> = {
  current: "Current",
  expiring_soon: "Expiring soon",
  expired: "Expired",
  missing: "Missing",
};

/** Reads a chosen file as base64 (no data-URL prefix), as POST /documents expects. */
export function readFileBase64(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => {
      if (typeof reader.result !== "string") return reject(new Error("The file could not be read."));
      resolve(reader.result.slice(reader.result.indexOf(",") + 1));
    };
    reader.onerror = () => reject(new Error("The file could not be read."));
    reader.readAsDataURL(file);
  });
}

const isForbidden = (e: unknown) => e instanceof ApiError && e.status === 403;

/** The training standing query. The worker page reuses it to hide the Training tab on 403. */
export const trainingStandingQuery = (workerId: string) => ({
  queryKey: ["training-standing", workerId],
  queryFn: () => get<TrainingItemStanding[]>(`/workers/${workerId}/training-standing`),
});

export function TrainingPanel({ workerId }: { workerId: string }) {
  const qc = useQueryClient();
  const me = useCurrentUser();
  const standing = useQuery(trainingStandingQuery(workerId));
  const records = useQuery({
    queryKey: ["training-records", workerId],
    queryFn: () => get<TrainingRecord[]>(`/workers/${workerId}/training-records`),
  });
  const items = useQuery({ queryKey: ["training-items"], queryFn: () => get<TrainingItem[]>("/training-items") });

  const [itemId, setItemId] = useState("");
  const [completedOn, setCompletedOn] = useState("");
  const [expiresOn, setExpiresOn] = useState("");
  const [certificateNumber, setCertificateNumber] = useState("");
  const [file, setFile] = useState<File | null>(null);
  const [recording, setRecording] = useState(false);

  const itemName = (id: string) => items.data?.find((i) => i.id === id)?.name ?? id;

  const refresh = () => {
    qc.invalidateQueries({ queryKey: ["training-standing", workerId] });
    qc.invalidateQueries({ queryKey: ["training-records", workerId] });
  };

  const record = useMutation({
    mutationFn: async (input: { body: Omit<NewTrainingRecord, "document_id">; file: File | null }) => {
      let documentId: string | null = null;
      if (input.file) {
        const content = await readFileBase64(input.file);
        const doc: NewWorkerDocument = {
          worker_id: workerId,
          category: "certification",
          title: `${itemName(input.body.item_id)} certificate`,
          filename: input.file.name,
          content_type: input.file.type,
          content_base64: content,
          expires_on: input.body.expires_on ?? null,
          confidential: false,
        };
        documentId = (await post<WorkerDocument>("/documents", doc)).id;
      }
      return post<TrainingRecord>(`/workers/${workerId}/training-records`, { ...input.body, document_id: documentId });
    },
    onSuccess: () => {
      setItemId("");
      setCompletedOn("");
      setExpiresOn("");
      setCertificateNumber("");
      setFile(null);
      setRecording(false);
      refresh();
    },
  });

  const verify = useMutation({
    // Verifying takes no body.
    mutationFn: (id: string) => api<TrainingRecord>("POST", `/training-records/${id}/verify`),
    onSuccess: refresh,
  });

  if ([standing, records].some((q) => isForbidden(q.error))) return null;

  const canManage = !!me.data && me.data.roles.some((r) => MANAGE_ROLES.includes(r));
  const canUpload = !!me.data && me.data.roles.some((r) => DOCUMENT_ROLES.includes(r));
  const failure = record.error ?? verify.error ?? standing.error ?? records.error;
  const canRecord = itemId !== "" && completedOn !== "" && (file === null || file.size <= MAX_BYTES);

  const closeRecord = () => {
    setRecording(false);
    // The file input is unmounted with the drawer, so forget the chosen file too.
    setFile(null);
    record.reset();
  };

  return (
    <div className="stack">
      <ErrorBanner error={failure ? errorText(failure) : null} />

      <Section title="Required training">
        <Table
          rows={standing.data ?? []}
          empty="No training is required for this worker's role."
          columns={[
            { header: "Item", cell: (s: TrainingItemStanding) => s.item_name },
            {
              header: "Standing",
              cell: (s: TrainingItemStanding) => <StatusBadge status={s.standing} label={STANDING_LABELS[s.standing]} />,
            },
          ]}
        />
      </Section>

      <Section
        title="Completion records"
        action={canManage && (
          <Button variant="secondary" size="sm" icon={Plus} onClick={() => setRecording(true)}>Record completion</Button>
        )}
      >
        <Table
          rows={records.data ?? []}
          empty="No completion records yet."
          columns={[
            { header: "Item", cell: (r: TrainingRecord) => itemName(r.item_id) },
            { header: "Completed", cell: (r: TrainingRecord) => r.completed_on },
            { header: "Expires", cell: (r: TrainingRecord) => r.expires_on ?? "Never" },
            { header: "Certificate", cell: (r: TrainingRecord) => r.certificate_number ?? (r.document_id ? "Attached" : "—") },
            {
              header: "Verified",
              cell: (r: TrainingRecord) =>
                r.verified_by ? (
                  <StatusBadge status="yes" label="Verified" />
                ) : canManage ? (
                  <button className="link" disabled={verify.isPending} onClick={() => verify.mutate(r.id)}>Verify</button>
                ) : (
                  <StatusBadge status="no" label="Not verified" />
                ),
            },
          ]}
        />
      </Section>

      {canManage && (
        <Drawer open={recording} onClose={closeRecord} title="Record completion">
          <form
            className="form"
            onSubmit={(e) => {
              e.preventDefault();
              if (!canRecord) return;
              record.mutate({
                body: {
                  item_id: itemId,
                  completed_on: completedOn,
                  expires_on: expiresOn === "" ? null : expiresOn,
                  certificate_number: certificateNumber.trim() === "" ? null : certificateNumber.trim(),
                },
                file: canUpload ? file : null,
              });
            }}
          >
            <ErrorBanner error={record.error ? errorText(record.error) : null} />
            <div className="row">
              <Field label="Item">
                <select value={itemId} onChange={(e) => setItemId(e.target.value)}>
                  <option value="">Choose an item</option>
                  {(items.data ?? []).filter((i) => i.active).map((i) => (
                    <option key={i.id} value={i.id}>{i.name}</option>
                  ))}
                </select>
              </Field>
              <Field label="Completed on">
                <input type="date" value={completedOn} onChange={(e) => setCompletedOn(e.target.value)} />
              </Field>
            </div>
            <div className="row">
              <Field label="Expires on">
                <input type="date" value={expiresOn} onChange={(e) => setExpiresOn(e.target.value)} />
              </Field>
              <Field label="Certificate number">
                <input value={certificateNumber} onChange={(e) => setCertificateNumber(e.target.value)} />
              </Field>
            </div>
            {canUpload && (
              <Field
                label="Certificate"
                hint="PDF, image, text or HTML, up to 10 MB."
                error={file && file.size > MAX_BYTES ? "The file must be at most 10 MB." : undefined}
              >
                <input
                  type="file"
                  accept=".pdf,.png,.jpg,.jpeg,.heic,.txt,.html"
                  onChange={(e) => setFile(e.target.files?.[0] ?? null)}
                />
              </Field>
            )}
            <div className="form-actions">
              <button type="submit" disabled={record.isPending || !canRecord}>
                {record.isPending ? "Saving…" : "Record completion"}
              </button>
              <Button variant="secondary" onClick={closeRecord}>Cancel</Button>
            </div>
          </form>
        </Drawer>
      )}
    </div>
  );
}
