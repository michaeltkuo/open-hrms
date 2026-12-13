/** My training: my standing, assignments and records, and certificate upload. Built by WP-513. */
import { useState, type FormEvent } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { get, post, ApiError } from "../lib/api";
import type {
  MyTrainingItem,
  NewWorkerDocument,
  SessionUser,
  TrainingAssignment,
  TrainingAssignmentStatus,
  TrainingItemStanding,
  TrainingRecord,
  TrainingStanding,
  TrainingSummary,
  Uuid,
  WorkerDocument,
} from "../lib/types";
import { Upload } from "lucide-react";
import {
  Alert,
  Button,
  Drawer,
  EmptyState,
  ErrorBanner,
  Field,
  PageHeader,
  Section,
  StatusBadge,
  Table,
  Tabs,
} from "../components/ui";

const STANDING: Record<TrainingStanding, string> = {
  current: "Current",
  expiring_soon: "Expiring soon",
  expired: "Expired",
  missing: "Missing",
};

const ASSIGNMENT_STATUS: Record<TrainingAssignmentStatus, string> = {
  open: "Open",
  done: "Done",
  cancelled: "Cancelled",
};

/** File types the document store accepts for a certificate (crates/core/src/documents.rs ALLOWED_TYPES). */
const CERT_TYPES: Record<string, string> = {
  pdf: "application/pdf",
  png: "image/png",
  jpg: "image/jpeg",
  jpeg: "image/jpeg",
};

const MAX_UPLOAD_BYTES = 10 * 1024 * 1024;

/** Dates arrive as "YYYY-MM-DD" (no time zone); parse them as local dates. */
function formatDay(iso: string | null | undefined): string {
  if (!iso) return "";
  const d = new Date(iso.length === 10 ? `${iso}T00:00:00` : iso);
  return d.toLocaleDateString("en-US", { year: "numeric", month: "short", day: "numeric" });
}

/** Reads a file as standard base64, without the data-URL prefix. */
function readBase64(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => {
      const result = typeof reader.result === "string" ? reader.result : "";
      resolve(result.slice(result.indexOf(",") + 1));
    };
    reader.onerror = () => reject(reader.error ?? new Error("The file could not be read."));
    reader.readAsDataURL(file);
  });
}

type TrainingTab = "standing" | "assignments" | "records";

export function MyTrainingPage() {
  const [tab, setTab] = useState<TrainingTab>("standing");
  const [uploadOpen, setUploadOpen] = useState(false);
  const [saved, setSaved] = useState(false);
  const me = useQuery({ queryKey: ["me"], queryFn: () => get<SessionUser>("/me") });
  const training = useQuery({ queryKey: ["my-training"], queryFn: () => get<TrainingSummary>("/me/training") });
  // Every active item a worker may certify, not only the required ones. Refused without a worker record.
  const choices = useQuery({
    queryKey: ["my-training-items"],
    queryFn: () => get<MyTrainingItem[]>("/me/training-items"),
    enabled: !!me.data?.worker_id,
  });

  const items = training.data?.standing ?? [];
  const itemName = (id: Uuid) =>
    items.find((s) => s.item_id === id)?.item_name ?? choices.data?.find((c) => c.id === id)?.name ?? "Unknown item";

  const assignments = training.data?.assignments ?? [];
  const records = training.data?.records ?? [];
  const workerId = me.data?.worker_id ?? null;

  return (
    <div className="worker-portal">
      <PageHeader
        title="My training"
        back={{ to: "/me", label: "My home" }}
        action={
          workerId ? (
            <Button
              icon={Upload}
              onClick={() => {
                setSaved(false);
                setUploadOpen(true);
              }}
            >
              Upload certificate
            </Button>
          ) : undefined
        }
      />
      <ErrorBanner error={training.error} />
      {me.data && me.data.worker_id === null && (
        <Alert tone="info">Your worker record could not be found, so you cannot upload a certificate.</Alert>
      )}
      {saved && <Alert tone="success">Certificate saved.</Alert>}
      {training.isPending && <p className="muted">Loading training…</p>}

      <Tabs
        label="Training sections"
        value={tab}
        onChange={setTab}
        tabs={[
          { key: "standing", label: "Standing", count: items.length },
          { key: "assignments", label: "Assignments", count: assignments.length },
          { key: "records", label: "Records", count: records.length },
        ]}
      />

      {tab === "standing" && (
        <Section title="My standing">
          <Table
            rows={items}
            empty="No required training."
            columns={[
              { header: "Item", cell: (r: TrainingItemStanding) => r.item_name },
              {
                header: "Standing",
                cell: (r: TrainingItemStanding) => <StatusBadge status={r.standing} label={STANDING[r.standing]} />,
              },
            ]}
          />
        </Section>
      )}

      {tab === "assignments" && (
        <Section title="My assignments">
          <Table
            rows={assignments}
            empty="No assignments."
            columns={[
              { header: "Item", cell: (r: TrainingAssignment) => itemName(r.item_id) },
              { header: "Due", cell: (r: TrainingAssignment) => formatDay(r.due_on) },
              {
                header: "Status",
                cell: (r: TrainingAssignment) => (
                  <StatusBadge
                    status={r.status === "open" ? "assigned" : r.status}
                    label={ASSIGNMENT_STATUS[r.status]}
                  />
                ),
              },
            ]}
          />
        </Section>
      )}

      {tab === "records" && (
        <Section title="My records">
          <Table
            rows={records}
            empty="No completions on record."
            columns={[
              { header: "Item", cell: (r: TrainingRecord) => itemName(r.item_id) },
              { header: "Completed", cell: (r: TrainingRecord) => formatDay(r.completed_on) },
              { header: "Expires", cell: (r: TrainingRecord) => (r.expires_on ? formatDay(r.expires_on) : "Never") },
              { header: "Certificate no.", cell: (r: TrainingRecord) => r.certificate_number ?? "" },
              {
                header: "Verified",
                cell: (r: TrainingRecord) =>
                  r.verified_by ? <StatusBadge status="yes" label="Yes" /> : <StatusBadge status="pending" />,
              },
            ]}
          />
        </Section>
      )}

      <Drawer open={uploadOpen} onClose={() => setUploadOpen(false)} title="Upload a certificate">
        <ErrorBanner error={choices.error} />
        {choices.isPending && <p className="muted">Loading…</p>}
        {workerId && choices.data && choices.data.length === 0 && (
          <EmptyState compact>No training items to certify yet.</EmptyState>
        )}
        {workerId && choices.data && choices.data.length > 0 && (
          <UploadForm
            workerId={workerId}
            items={choices.data}
            onSaved={() => {
              setSaved(true);
              setUploadOpen(false);
            }}
            onCancel={() => setUploadOpen(false)}
          />
        )}
      </Drawer>
    </div>
  );
}

function UploadForm({
  workerId,
  items,
  onSaved,
  onCancel,
}: {
  workerId: Uuid;
  items: MyTrainingItem[];
  onSaved: () => void;
  onCancel: () => void;
}) {
  const qc = useQueryClient();
  const [itemId, setItemId] = useState(items[0]?.id ?? "");
  const [completedOn, setCompletedOn] = useState("");
  const [expiresOn, setExpiresOn] = useState("");
  const [certificateNumber, setCertificateNumber] = useState("");
  const [file, setFile] = useState<File | null>(null);

  const upload = useMutation({
    mutationFn: async () => {
      if (!file) throw new Error("Choose a certificate file.");
      const ext = file.name.split(".").pop()?.toLowerCase() ?? "";
      const contentType = CERT_TYPES[ext];
      if (!contentType) throw new Error("Use a PDF, PNG or JPEG file.");
      if (file.size > MAX_UPLOAD_BYTES) throw new Error("The file is larger than 10 MB.");
      const itemName = items.find((s) => s.id === itemId)?.name ?? "Certificate";

      const doc: NewWorkerDocument = {
        worker_id: workerId,
        category: "certification",
        title: `${itemName} certificate`,
        filename: file.name,
        content_type: contentType,
        content_base64: await readBase64(file),
        expires_on: null,
        confidential: false,
      };
      const created = await post<WorkerDocument>("/documents", doc);
      return post<TrainingRecord>(`/workers/${workerId}/training-records`, {
        item_id: itemId,
        completed_on: completedOn,
        expires_on: expiresOn === "" ? null : expiresOn,
        document_id: created.id,
        certificate_number: certificateNumber.trim() === "" ? null : certificateNumber.trim(),
      });
    },
    onSuccess: () => {
      onSaved();
      setFile(null);
      setCompletedOn("");
      setExpiresOn("");
      setCertificateNumber("");
      qc.invalidateQueries({ queryKey: ["my-training"] });
    },
  });

  function submit(e: FormEvent) {
    e.preventDefault();
    upload.mutate();
  }

  const serverError = upload.error instanceof ApiError ? upload.error.field("completed_on") : undefined;

  return (
    <form className="form" onSubmit={submit}>
      <ErrorBanner error={upload.error} />
      <Field label="Item">
        <select value={itemId} onChange={(e) => setItemId(e.target.value)} required>
          {items.map((s) => (
            <option key={s.id} value={s.id}>
              {s.name}
            </option>
          ))}
        </select>
      </Field>
      <Field label="Completed on" error={serverError}>
        <input type="date" value={completedOn} onChange={(e) => setCompletedOn(e.target.value)} required />
      </Field>
      <Field label="Expires on (optional)">
        <input type="date" value={expiresOn} onChange={(e) => setExpiresOn(e.target.value)} />
      </Field>
      <Field label="Certificate number (optional)">
        <input value={certificateNumber} onChange={(e) => setCertificateNumber(e.target.value)} maxLength={100} />
      </Field>
      <Field label="Certificate file" hint="PDF, PNG or JPEG, up to 10 MB">
        <input
          type="file"
          accept=".pdf,.png,.jpg,.jpeg,application/pdf,image/png,image/jpeg"
          onChange={(e) => setFile(e.target.files?.[0] ?? null)}
          required
        />
      </Field>
      <div className="form-actions">
        <Button type="submit" icon={Upload} disabled={upload.isPending || file === null || completedOn === ""}>
          {upload.isPending ? "Uploading…" : "Upload certificate"}
        </Button>
        <Button variant="secondary" onClick={onCancel}>
          Cancel
        </Button>
      </div>
    </form>
  );
}
