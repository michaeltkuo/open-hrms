/** Contractor payments (WP-412): filter payments by contractor and paid-on dates, record a payment against approved
 * work logs, and void a payment with a reason. Card payments are reported on 1099-K, so they show as not reportable.
 * Listing needs pay read; recording and voiding need pay manage. The API still decides. */
import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ApiError, get, post } from "../lib/api";
import type { ContractorPayment, ContractorPaymentMethod, ContractorPaymentNew, LegalEmployer, WorkLog, Worker } from "../lib/types";
import { Plus } from "lucide-react";
import { Button, Drawer, ErrorBanner, Field, FilterBar, PageHeader, StatusBadge, Table } from "../components/ui";
import { can, fmtDay, fmtHours, fmtMoney, isoDay, useMe } from "./TimeEntriesPage";
import { workerName } from "./WorkersPage";
import { dollarsToCents, labelOf } from "./PayRunsPage";

const METHODS: ContractorPaymentMethod[] = ["ach", "check", "card", "cash", "other"];

interface PaymentForm {
  workerId: string;
  legalEmployerId: string;
  paidOn: string;
  amount: string;
  method: ContractorPaymentMethod;
  reference: string;
  memo: string;
  workLogIds: string[];
}

const emptyForm = (): PaymentForm => ({
  workerId: "",
  legalEmployerId: "",
  paidOn: isoDay(),
  amount: "",
  method: "ach",
  reference: "",
  memo: "",
  workLogIds: [],
});

export function ContractorPaymentsPage() {
  const qc = useQueryClient();
  const me = useMe();
  const canManage = can(me.data, "payManage");
  const canRead = can(me.data, "payRead");

  const [workerFilter, setWorkerFilter] = useState("");
  const [from, setFrom] = useState("");
  const [to, setTo] = useState("");
  const [form, setForm] = useState<PaymentForm>(emptyForm);
  const [formError, setFormError] = useState<string | null>(null);
  const [open, setOpen] = useState(false);
  const [voidId, setVoidId] = useState<string | null>(null);
  const [voidReason, setVoidReason] = useState("");
  const [voidError, setVoidError] = useState<string | null>(null);

  const params = new URLSearchParams();
  if (workerFilter) params.set("worker_id", workerFilter);
  if (from) params.set("from", from);
  if (to) params.set("to", to);
  const query = params.toString();

  const payments = useQuery({
    queryKey: ["contractor-payments", workerFilter, from, to],
    queryFn: () => get<ContractorPayment[]>(`/contractor-payments${query ? `?${query}` : ""}`),
    enabled: canRead,
  });
  const workers = useQuery({ queryKey: ["workers"], queryFn: () => get<Worker[]>("/workers"), enabled: canRead || canManage });
  const employers = useQuery({ queryKey: ["legal-employers"], queryFn: () => get<LegalEmployer[]>("/legal-employers") });
  const approvedLogs = useQuery({
    queryKey: ["work-logs", "approved", form.workerId],
    queryFn: () => get<WorkLog[]>(`/work-logs?status=approved&worker_id=${form.workerId}`),
    enabled: canManage && form.workerId !== "",
  });

  const contractors = (workers.data ?? []).filter((w) => w.worker_type === "contractor");
  const nameOf = (id: string) => {
    const w = workers.data?.find((x) => x.id === id);
    return w ? workerName(w) : id;
  };
  const employerName = (id: string) => employers.data?.find((e) => e.id === id)?.name ?? "—";

  const record = useMutation({
    mutationFn: (body: ContractorPaymentNew) => post<ContractorPayment>("/contractor-payments", body),
    onSuccess: () => {
      setForm(emptyForm());
      setFormError(null);
      setOpen(false);
      qc.invalidateQueries({ queryKey: ["contractor-payments"] });
      qc.invalidateQueries({ queryKey: ["work-logs"] });
    },
  });
  const voidPayment = useMutation({
    mutationFn: ({ id, reason }: { id: string; reason: string }) =>
      post<ContractorPayment>(`/contractor-payments/${id}/void`, { reason }),
    onSuccess: () => {
      setVoidId(null);
      setVoidReason("");
      setVoidError(null);
      qc.invalidateQueries({ queryKey: ["contractor-payments"] });
      qc.invalidateQueries({ queryKey: ["work-logs"] });
    },
  });

  const submit = () => {
    const cents = dollarsToCents(form.amount);
    if (cents === null || Number.isNaN(cents) || cents <= 0) {
      setFormError("Enter the amount paid, in dollars.");
      return;
    }
    setFormError(null);
    const body: ContractorPaymentNew = {
      worker_id: form.workerId,
      legal_employer_id: form.legalEmployerId,
      paid_on: form.paidOn,
      amount: cents,
      method: form.method,
      reference: form.reference.trim() === "" ? null : form.reference.trim(),
      memo: form.memo.trim() === "" ? null : form.memo.trim(),
      work_log_ids: form.workLogIds,
    };
    record.mutate(body);
  };

  const closeDrawer = () => {
    setOpen(false);
    setForm(emptyForm());
    setFormError(null);
    record.reset();
  };

  const toggleLog = (id: string) =>
    setForm((f) => ({
      ...f,
      workLogIds: f.workLogIds.includes(id) ? f.workLogIds.filter((x) => x !== id) : [...f.workLogIds, id],
    }));

  const recordErr = record.error instanceof ApiError ? record.error : null;
  const voidErr = voidPayment.error instanceof ApiError ? voidPayment.error : null;

  return (
    <>
      <PageHeader
        title="Contractor payments"
        description="Payments to contractors against approved work logs. Card payments go on 1099-K, not 1099-NEC."
        action={canManage ? <Button icon={Plus} onClick={() => setOpen(true)}>Record payment</Button> : undefined}
      />
      <ErrorBanner error={payments.error ?? workers.error ?? voidPayment.error} />

      {canRead && (
        <FilterBar>
          <Field label="Contractor">
            <select value={workerFilter} onChange={(e) => setWorkerFilter(e.target.value)}>
              <option value="">All contractors</option>
              {contractors.map((w) => (
                <option key={w.id} value={w.id}>{workerName(w)}</option>
              ))}
            </select>
          </Field>
          <Field label="Paid from">
            <input type="date" value={from} onChange={(e) => setFrom(e.target.value)} />
          </Field>
          <Field label="Paid to">
            <input type="date" value={to} onChange={(e) => setTo(e.target.value)} />
          </Field>
        </FilterBar>
      )}

      {payments.isLoading ? (
        <p className="muted">Loading…</p>
      ) : (
        <Table<ContractorPayment>
          rows={payments.data ?? []}
          empty="No contractor payments match these filters."
          columns={[
            { header: "Paid on", cell: (p) => fmtDay(p.paid_on) },
            { header: "Contractor", cell: (p) => nameOf(p.worker_id) },
            { header: "Employer", cell: (p) => employerName(p.legal_employer_id) },
            { header: "Amount", align: "right", cell: (p) => fmtMoney(p.amount) },
            { header: "Method", cell: (p) => labelOf(p.method) },
            { header: "Reference", cell: (p) => p.reference ?? "—" },
            { header: "Work logs", align: "right", cell: (p) => p.work_log_ids.length },
            { header: "1099-NEC", cell: (p) => (p.reportable_1099 ? "Reportable" : "Not reportable") },
            {
              header: "Status",
              cell: (p) =>
                p.voided ? (
                  <>
                    <StatusBadge status="voided" />
                    {p.void_reason && <small className="subtle"> {p.void_reason}</small>}
                  </>
                ) : (
                  <StatusBadge status="active" />
                ),
            },
            {
              header: "",
              key: "actions",
              cell: (p) => {
                if (!canManage || p.voided) return null;
                if (voidId !== p.id) {
                  return (
                    <div className="row-actions">
                      <button className="link danger" onClick={() => { setVoidId(p.id); setVoidReason(""); setVoidError(null); }}>
                        Void
                      </button>
                    </div>
                  );
                }
                return (
                  <form
                    className="row-actions"
                    onSubmit={(e) => {
                      e.preventDefault();
                      if (voidReason.trim() === "") {
                        setVoidError("Give a reason for voiding this payment.");
                        return;
                      }
                      voidPayment.mutate({ id: p.id, reason: voidReason.trim() });
                    }}
                  >
                    <input
                      aria-label="Void reason"
                      placeholder="Reason"
                      value={voidReason}
                      onChange={(e) => setVoidReason(e.target.value)}
                    />
                    <Button type="submit" variant="danger" size="sm" disabled={voidPayment.isPending}>Confirm void</Button>
                    <button type="button" className="link" onClick={() => setVoidId(null)}>Cancel</button>
                    {voidError && <small className="error">{voidError}</small>}
                    {voidErr?.field("reason") && <small className="error">{voidErr.field("reason")}</small>}
                  </form>
                );
              },
            },
          ]}
        />
      )}

      {canManage && (
        <Drawer open={open} onClose={closeDrawer} title="Record payment">
        <form
          className="form"
          onSubmit={(e) => {
            e.preventDefault();
            submit();
          }}
        >
          {(formError || (recordErr && !recordErr.fields.length)) && <ErrorBanner error={formError ?? recordErr} />}
          <div className="row">
            <Field label="Contractor" error={recordErr?.field("worker_id")}>
              <select
                value={form.workerId}
                onChange={(e) => setForm({ ...form, workerId: e.target.value, workLogIds: [] })}
              >
                <option value="">Choose a contractor</option>
                {contractors.map((w) => (
                  <option key={w.id} value={w.id}>{workerName(w)}</option>
                ))}
              </select>
            </Field>
            <Field label="Legal employer" error={recordErr?.field("legal_employer_id")}>
              <select value={form.legalEmployerId} onChange={(e) => setForm({ ...form, legalEmployerId: e.target.value })}>
                <option value="">Choose an employer</option>
                {(employers.data ?? []).map((e) => (
                  <option key={e.id} value={e.id}>{e.name}</option>
                ))}
              </select>
            </Field>
          </div>
          <div className="row">
            <Field label="Paid on" error={recordErr?.field("paid_on")}>
              <input type="date" value={form.paidOn} onChange={(e) => setForm({ ...form, paidOn: e.target.value })} />
            </Field>
            <Field label="Amount ($)" error={recordErr?.field("amount")}>
              <input inputMode="decimal" value={form.amount} onChange={(e) => setForm({ ...form, amount: e.target.value })} />
            </Field>
            <Field label="Method" error={recordErr?.field("method")}>
              <select value={form.method} onChange={(e) => setForm({ ...form, method: e.target.value as ContractorPaymentMethod })}>
                {METHODS.map((m) => (
                  <option key={m} value={m}>{labelOf(m)}</option>
                ))}
              </select>
            </Field>
          </div>
          <div className="row">
            <Field label="Reference" hint="Check or transfer number." error={recordErr?.field("reference")}>
              <input value={form.reference} onChange={(e) => setForm({ ...form, reference: e.target.value })} />
            </Field>
            <Field label="Memo" error={recordErr?.field("memo")}>
              <input value={form.memo} onChange={(e) => setForm({ ...form, memo: e.target.value })} />
            </Field>
          </div>

          <fieldset className="checks">
            <legend>Approved work logs this payment covers</legend>
            {form.workerId === "" && <p className="muted small">Choose a contractor to see their approved work logs.</p>}
            {form.workerId !== "" && approvedLogs.data?.length === 0 && <p className="muted small">No approved work logs are waiting for payment.</p>}
            {(approvedLogs.data ?? []).map((log) => (
              <label key={log.id} className="field check">
                <input type="checkbox" checked={form.workLogIds.includes(log.id)} onChange={() => toggleLog(log.id)} />
                <span>
                  {fmtDay(log.work_date)} · {log.description} · {log.minutes !== null ? `${fmtHours(log.minutes)} h` : `${log.quantity ?? ""}`} ·{" "}
                  {fmtMoney(log.amount)}
                </span>
              </label>
            ))}
            {recordErr?.field("work_log_ids") && <small className="error">{recordErr.field("work_log_ids")}</small>}
          </fieldset>

          <div className="form-actions">
            <button type="submit" disabled={record.isPending || form.workerId === "" || form.legalEmployerId === ""}>
              Record payment
            </button>
            <Button variant="secondary" onClick={closeDrawer}>Cancel</Button>
          </div>
        </form>
        </Drawer>
      )}
    </>
  );
}
