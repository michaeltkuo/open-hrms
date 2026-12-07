/** Worker and organization documents: filter, upload, download, archive, and expiring items. Built by WP-214. */
import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ApiError, get, getToken, post } from "../lib/api";
import type { DocumentCategory, NewWorkerDocument, Worker, WorkerDocument } from "../lib/types";
import { ErrorBanner, Field, PageHeader, Table } from "../components/ui";

const MAX_BYTES = 10 * 1024 * 1024;

const CATEGORIES: { value: DocumentCategory; label: string }[] = [
  { value: "offer_letter", label: "Offer letter" },
  { value: "contractor_agreement", label: "Contractor agreement" },
  { value: "tax_form", label: "Tax form" },
  { value: "i9", label: "I-9" },
  { value: "identity", label: "Identity" },
  { value: "certificate_of_insurance", label: "Certificate of insurance" },
  { value: "business_license", label: "Business license" },
  { value: "policy", label: "Policy" },
  { value: "medical", label: "Medical" },
  { value: "certification", label: "Certification" },
  { value: "other", label: "Other" },
];

const categoryLabel = (c: DocumentCategory) => CATEGORIES.find((x) => x.value === c)?.label ?? c;

/** Upload state for the chosen file: the base64 body (no data-URL prefix) and its metadata. */
interface PickedFile {
  filename: string;
  contentType: string;
  base64: string;
}

const emptyForm = {
  workerId: "",
  category: "other" as DocumentCategory,
  title: "",
  expiresOn: "",
  confidential: false,
};

export function DocumentsPage() {
  const qc = useQueryClient();
  const workers = useQuery({ queryKey: ["workers"], queryFn: () => get<Worker[]>("/workers") });
  const [filterWorker, setFilterWorker] = useState("");
  const [filterCategory, setFilterCategory] = useState("");
  const [form, setForm] = useState(emptyForm);
  const [picked, setPicked] = useState<PickedFile | null>(null);
  const [localError, setLocalError] = useState<string | null>(null);
  const [downloadError, setDownloadError] = useState<string | null>(null);

  const params = new URLSearchParams();
  if (filterWorker) params.set("worker_id", filterWorker);
  if (filterCategory) params.set("category", filterCategory);
  const query = params.toString();

  const documents = useQuery({
    queryKey: ["documents", filterWorker, filterCategory],
    queryFn: () => get<WorkerDocument[]>(`/documents${query ? `?${query}` : ""}`),
  });
  const expiring = useQuery({
    queryKey: ["documents-expiring"],
    queryFn: () => get<WorkerDocument[]>("/documents/expiring?within_days=30"),
  });

  const workerName = (id: string | null) => {
    if (!id) return "Organization";
    const w = workers.data?.find((x) => x.id === id);
    return w ? `${w.legal_first_name} ${w.legal_last_name}` : "Worker";
  };

  const refresh = () => {
    qc.invalidateQueries({ queryKey: ["documents"] });
    qc.invalidateQueries({ queryKey: ["documents-expiring"] });
  };

  const upload = useMutation({
    mutationFn: (body: NewWorkerDocument) => post<WorkerDocument>("/documents", body),
    onSuccess: () => {
      setForm(emptyForm);
      setPicked(null);
      setLocalError(null);
      refresh();
    },
  });
  const archive = useMutation({
    mutationFn: (d: WorkerDocument) => post<WorkerDocument>(`/documents/${d.id}/archive`, {}),
    onSuccess: refresh,
  });

  /** Reads the chosen file as a data URL and keeps only the base64 part. */
  const pickFile = (file: File | undefined) => {
    setLocalError(null);
    setPicked(null);
    if (!file) return;
    if (file.size > MAX_BYTES) {
      setLocalError("The file must be at most 10 MB.");
      return;
    }
    const reader = new FileReader();
    reader.onload = () => {
      if (typeof reader.result !== "string") return;
      const comma = reader.result.indexOf(",");
      setPicked({ filename: file.name, contentType: file.type, base64: reader.result.slice(comma + 1) });
      if (form.title.trim() === "") setForm((f) => ({ ...f, title: file.name }));
    };
    reader.readAsDataURL(file);
  };

  const submit = () => {
    if (!picked) {
      setLocalError("Choose a file to upload.");
      return;
    }
    setLocalError(null);
    upload.mutate({
      worker_id: form.workerId || null,
      category: form.category,
      title: form.title,
      filename: picked.filename,
      content_type: picked.contentType,
      content_base64: picked.base64,
      expires_on: form.expiresOn || null,
      confidential: form.confidential,
    });
  };

  /** Fetches the bytes with the bearer token and saves them through a temporary object URL. */
  const download = async (d: WorkerDocument) => {
    setDownloadError(null);
    const token = getToken();
    const res = await fetch(`/api/v1/documents/${d.id}/content`, {
      headers: token ? { authorization: `Bearer ${token}` } : {},
    });
    if (!res.ok) {
      setDownloadError(`Download failed (HTTP ${res.status}).`);
      return;
    }
    const blob = await res.blob();
    const url = URL.createObjectURL(blob);
    const link = document.createElement("a");
    link.href = url;
    link.download = d.filename;
    link.click();
    window.setTimeout(() => URL.revokeObjectURL(url), 10_000);
  };

  const err = upload.error instanceof ApiError ? upload.error : null;
  const documentColumns = (withArchive: boolean) => [
    { header: "Title", cell: (d: WorkerDocument) => d.title },
    { header: "Category", cell: (d: WorkerDocument) => categoryLabel(d.category) },
    { header: "Worker", cell: (d: WorkerDocument) => workerName(d.worker_id) },
    { header: "Expires", cell: (d: WorkerDocument) => d.expires_on ?? "—" },
    { header: "Confidential", cell: (d: WorkerDocument) => (d.confidential ? "Yes" : "No") },
    {
      header: "",
      cell: (d: WorkerDocument) => (
        <>
          <button className="link" onClick={() => download(d)}>Download</button>
          {withArchive && (
            <>
              {" "}
              <button className="link" onClick={() => archive.mutate(d)} disabled={archive.isPending}>
                Archive
              </button>
            </>
          )}
        </>
      ),
    },
  ];

  return (
    <>
      <PageHeader title="Documents" />
      <ErrorBanner error={workers.error ?? documents.error ?? expiring.error ?? archive.error ?? downloadError ?? localError} />

      <div className="row">
        <Field label="Worker">
          <select value={filterWorker} onChange={(e) => setFilterWorker(e.target.value)}>
            <option value="">All workers</option>
            {(workers.data ?? []).map((w) => (
              <option key={w.id} value={w.id}>
                {w.legal_first_name} {w.legal_last_name}
              </option>
            ))}
          </select>
        </Field>
        <Field label="Category">
          <select value={filterCategory} onChange={(e) => setFilterCategory(e.target.value)}>
            <option value="">All categories</option>
            {CATEGORIES.map((c) => (
              <option key={c.value} value={c.value}>
                {c.label}
              </option>
            ))}
          </select>
        </Field>
      </div>

      <Table rows={documents.data ?? []} empty="No documents match these filters." columns={documentColumns(true)} />

      <h2>Expiring in 30 days</h2>
      <Table rows={expiring.data ?? []} empty="Nothing expires in the next 30 days." columns={documentColumns(false)} />

      <form
        className="card form"
        onSubmit={(e) => {
          e.preventDefault();
          submit();
        }}
      >
        <h2>Upload document</h2>
        {err && !err.fields.length && <ErrorBanner error={err} />}
        <Field label="File" error={err?.field("content_base64") ?? err?.field("content_type")}>
          <input
            type="file"
            accept=".pdf,.png,.jpg,.jpeg,.heic,.html,.txt,application/pdf,image/png,image/jpeg,image/heic,text/html,text/plain"
            onChange={(e) => pickFile(e.target.files?.[0])}
          />
        </Field>
        {picked && <p className="muted">{picked.filename} ({picked.contentType || "unknown type"})</p>}
        <Field label="Worker" error={err?.field("worker_id")}>
          <select value={form.workerId} onChange={(e) => setForm({ ...form, workerId: e.target.value })}>
            <option value="">Organization (no worker)</option>
            {(workers.data ?? []).map((w) => (
              <option key={w.id} value={w.id}>
                {w.legal_first_name} {w.legal_last_name}
              </option>
            ))}
          </select>
        </Field>
        <Field label="Category" error={err?.field("category")}>
          <select value={form.category} onChange={(e) => setForm({ ...form, category: e.target.value as DocumentCategory })}>
            {CATEGORIES.map((c) => (
              <option key={c.value} value={c.value}>
                {c.label}
              </option>
            ))}
          </select>
        </Field>
        <Field label="Title" error={err?.field("title")}>
          <input value={form.title} onChange={(e) => setForm({ ...form, title: e.target.value })} />
        </Field>
        <Field label="Expires on (optional)" error={err?.field("expires_on")}>
          <input type="date" value={form.expiresOn} onChange={(e) => setForm({ ...form, expiresOn: e.target.value })} />
        </Field>
        <label className="field">
          <span>
            <input
              type="checkbox"
              checked={form.confidential}
              onChange={(e) => setForm({ ...form, confidential: e.target.checked })}
            />{" "}
            Confidential (I-9, identity and medical files are always confidential)
          </span>
        </label>
        <button type="submit" disabled={upload.isPending}>
          Upload
        </button>
      </form>
    </>
  );
}
