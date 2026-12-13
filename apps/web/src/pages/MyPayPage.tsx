/** My pay: locked pay by run, contractor payments, tax forms to download, and unit-count pay inputs (WP-413). */
import { useState, type FormEvent } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { get, post, getToken, ApiError } from "../lib/api";
import type { ContractorPayment, MyPayRun, NewMyPayInput, PayInput, YearEndForm } from "../lib/types";
import { useLocation } from "react-router-dom";
import { Download, Send, Wallet } from "lucide-react";
import {
  Alert,
  Badge,
  Button,
  EmptyState,
  ErrorBanner,
  Field,
  PageHeader,
  Section,
  StatusBadge,
  Table,
  Tabs,
  humanize,
} from "../components/ui";
import { hours } from "../components/TimeOffPanel";

/** Longest unit label (server limit, crates/core/src/pay_inputs.rs). */
const MAX_UNIT_LABEL = 50;
/** Largest unit count (server limit, MAX_QUANTITY). */
const MAX_QUANTITY = 1_000_000;
/** Longest note (server limit, MAX_NOTE_LEN). */
const MAX_NOTE = 500;

/** Cents as dollars: 123456 becomes "$1,234.56". */
const money = (c: number) => (c / 100).toLocaleString("en-US", { style: "currency", currency: "USD" });

/** A "YYYY-MM-DD" date at local midnight, so it does not shift a day in US time zones. */
const fmtDate = (iso: string) =>
  new Date(`${iso}T00:00:00`).toLocaleDateString("en-US", { year: "numeric", month: "short", day: "numeric" });

/** Today's date in the local time zone as "YYYY-MM-DD". */
const todayIso = () => new Date().toLocaleDateString("en-CA");

const FORM_LABEL: Record<YearEndForm["kind"], string> = { w2: "W-2", nec1099: "1099-NEC" };

/** Downloads a stored document. A plain link cannot send the bearer token, so fetch it and save the blob. */
async function downloadDocument(documentId: string, filename: string): Promise<void> {
  const token = getToken();
  const res = await fetch(`/api/v1/documents/${documentId}/content`, {
    headers: token ? { authorization: `Bearer ${token}` } : {},
  });
  if (!res.ok) throw new Error(`Download failed (HTTP ${res.status}).`);
  const url = URL.createObjectURL(await res.blob());
  const link = document.createElement("a");
  link.href = url;
  link.download = filename;
  document.body.appendChild(link);
  link.click();
  link.remove();
  URL.revokeObjectURL(url);
}

export function MyPayPage() {
  const runs = useQuery({ queryKey: ["my-pay"], queryFn: () => get<MyPayRun[]>("/me/pay") });
  const payments = useQuery({ queryKey: ["my-payments"], queryFn: () => get<ContractorPayment[]>("/me/payments") });
  const forms = useQuery({ queryKey: ["my-tax-forms"], queryFn: () => get<YearEndForm[]>("/me/tax-forms") });
  // /me/tax-forms renders this page too; open it on the Tax forms tab.
  const location = useLocation();
  const [tab, setTab] = useState<PayTab>(location.pathname === "/me/tax-forms" ? "tax" : "pay");

  return (
    <div className="worker-portal">
      <PageHeader title="My pay" back={{ to: "/me", label: "My home" }} />
      <ErrorBanner error={runs.error ?? payments.error ?? forms.error} />

      <Tabs
        label="Pay sections"
        value={tab}
        onChange={setTab}
        tabs={[
          { key: "pay", label: "Pay" },
          { key: "tax", label: "Tax forms" },
          { key: "units", label: "Unit counts" },
        ]}
      />

      {tab === "pay" && (
        <div className="stack">
          {runs.isPending && <p className="muted">Loading pay…</p>}
          {runs.data && runs.data.length === 0 && <EmptyState icon={Wallet} title="No locked pay yet." />}
          {(runs.data ?? []).map((run) => (
            <PayRunCard key={run.pay_run_id} run={run} />
          ))}

          <Section title="Payments">
            {payments.isPending && <p className="muted">Loading payments…</p>}
            {payments.data && (
              <Table
                rows={payments.data}
                empty="No contractor payments yet."
                columns={[
                  { header: "Paid on", cell: (p) => fmtDate(p.paid_on) },
                  { header: "Method", cell: (p) => humanize(p.method) },
                  {
                    header: "Amount",
                    align: "right",
                    cell: (p) => (p.voided ? <StatusBadge status="voided" /> : money(p.amount)),
                  },
                  { header: "Reference", cell: (p) => p.reference ?? "" },
                  {
                    header: "Memo",
                    cell: (p) => (p.voided ? `Voided: ${p.void_reason ?? "no reason given"}` : (p.memo ?? "")),
                  },
                ]}
              />
            )}
          </Section>
        </div>
      )}

      {tab === "tax" && <TaxFormsSection forms={forms.data} loading={forms.isPending} />}

      {tab === "units" && <PayInputSection />}
    </div>
  );
}

type PayTab = "pay" | "tax" | "units";

/** One locked run: period, pay date, gross and its lines. */
function PayRunCard({ run }: { run: MyPayRun }) {
  return (
    <Section
      title={`${fmtDate(run.start_date)} – ${fmtDate(run.end_date)}`}
      description={`Paid ${fmtDate(run.pay_date)}`}
      action={
        <Badge tone="success" dot={false}>
          Gross {money(run.gross)}
        </Badge>
      }
    >
      <Table
        rows={run.lines}
        empty="No lines in this run."
        columns={[
          { header: "Earning", cell: (l) => humanize(l.earning) },
          { header: "Details", cell: (l) => l.explanation },
          { header: "Hours", align: "right", cell: (l) => (l.minutes === null ? "" : `${hours(l.minutes)} h`) },
          { header: "Amount", align: "right", cell: (l) => money(l.amount) },
        ]}
      />
    </Section>
  );
}

/** Tax forms with a document attached. Each one downloads its PDF. */
function TaxFormsSection({ forms, loading }: { forms: YearEndForm[] | undefined; loading: boolean }) {
  const download = useMutation({
    mutationFn: (f: YearEndForm) => {
      if (!f.document_id) throw new Error("This form has no document.");
      return downloadDocument(f.document_id, `${FORM_LABEL[f.kind]}-${f.tax_year}.pdf`);
    },
  });
  const pendingId = download.isPending ? download.variables?.id : undefined;

  return (
    <Section title="Tax forms">
      <div id="tax-forms" />
      <ErrorBanner error={download.error} />
      {loading && <p className="muted">Loading tax forms…</p>}
      {forms && (
        <Table
          rows={forms}
          empty="No tax forms are available yet."
          columns={[
            { header: "Tax year", cell: (f) => String(f.tax_year) },
            { header: "Form", cell: (f) => FORM_LABEL[f.kind] },
            { header: "Status", cell: (f) => <StatusBadge status={f.status} /> },
            { header: "Amount", align: "right", cell: (f) => money(f.box1_or_wages) },
            {
              header: "",
              key: "actions",
              cell: (f) => (
                <div className="row-actions">
                  <Button
                    variant="secondary"
                    size="sm"
                    icon={Download}
                    disabled={download.isPending}
                    onClick={() => download.mutate(f)}
                  >
                    {pendingId === f.id ? "Downloading…" : "Download"}
                  </Button>
                </div>
              ),
            },
          ]}
        />
      )}
    </Section>
  );
}

/** Submit a unit count and see the status of past submissions. Commission sales need pay management, so they are not offered here. */
function PayInputSection() {
  const qc = useQueryClient();
  const inputs = useQuery({ queryKey: ["my-pay-inputs"], queryFn: () => get<PayInput[]>("/me/pay-inputs") });
  const [date, setDate] = useState(todayIso);
  const [quantity, setQuantity] = useState("");
  const [unitLabel, setUnitLabel] = useState("");
  const [note, setNote] = useState("");

  const qty = Number(quantity);
  const qtyValid = quantity !== "" && Number.isInteger(qty) && qty >= 1 && qty <= MAX_QUANTITY;
  const labelValid = unitLabel.trim() !== "" && unitLabel.trim().length <= MAX_UNIT_LABEL;

  const submit = useMutation({
    mutationFn: (body: NewMyPayInput) => post<PayInput>("/me/pay-inputs", body),
    onSuccess: () => {
      setQuantity("");
      setUnitLabel("");
      setNote("");
      qc.invalidateQueries({ queryKey: ["my-pay-inputs"] });
    },
  });

  function onSubmit(e: FormEvent) {
    e.preventDefault();
    if (!qtyValid || !labelValid || note.length > MAX_NOTE) return;
    submit.mutate({
      date,
      kind: { type: "units", role_id: null, quantity: qty, unit_label: unitLabel.trim() },
      note: note.trim() === "" ? null : note.trim(),
    });
  }

  const apiDate = submit.error instanceof ApiError ? submit.error.field("date") : undefined;

  return (
    <div className="stack">
      <Section title="Submit a unit count">
        <form className="form" onSubmit={onSubmit}>
          <ErrorBanner error={submit.error} />
          {submit.isSuccess && <Alert tone="success">Submitted for approval.</Alert>}
          <Field label="Date" error={apiDate}>
            <input type="date" value={date} onChange={(e) => setDate(e.target.value)} required />
          </Field>
          <Field label="Count">
            <input
              type="number"
              min={1}
              max={MAX_QUANTITY}
              step={1}
              value={quantity}
              onChange={(e) => setQuantity(e.target.value)}
              required
            />
          </Field>
          <Field
            label="What was counted"
            hint="For example, classes"
            error={unitLabel.length > MAX_UNIT_LABEL ? `Keep it to ${MAX_UNIT_LABEL} characters.` : undefined}
          >
            <input value={unitLabel} onChange={(e) => setUnitLabel(e.target.value)} required />
          </Field>
          <Field
            label="Note (optional)"
            error={note.length > MAX_NOTE ? `Keep the note to ${MAX_NOTE} characters.` : undefined}
          >
            <textarea value={note} onChange={(e) => setNote(e.target.value)} rows={2} />
          </Field>
          <div className="form-actions">
            <Button
              type="submit"
              icon={Send}
              disabled={submit.isPending || !qtyValid || !labelValid || note.length > MAX_NOTE || date === ""}
            >
              {submit.isPending ? "Saving…" : "Submit"}
            </Button>
          </div>
        </form>
      </Section>
      <Section title="My submissions">
        {inputs.isPending && <p className="muted">Loading submissions…</p>}
        {inputs.data && (
          <Table
            rows={inputs.data}
            empty="You have not submitted anything yet."
            columns={[
              { header: "Date", cell: (i) => fmtDate(i.date) },
              { header: "Kind", cell: (i) => humanize(i.kind.type) },
              {
                header: "Details",
                cell: (i) => (i.kind.type === "units" ? `${i.kind.quantity} ${i.kind.unit_label}` : (i.note ?? "")),
              },
              { header: "Status", cell: (i) => <StatusBadge status={i.status} /> },
            ]}
          />
        )}
      </Section>
    </div>
  );
}
