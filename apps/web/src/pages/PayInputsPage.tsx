/** Pay inputs (WP-412): commission sales, unit counts, bonuses, reimbursements and adjustments waiting for a decision.
 * Filter by status (default: submitted), approve or reject submitted inputs, and add one for a worker.
 * Listing needs pay read; approving, rejecting and adding need pay manage. The API still decides. */
import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ApiError, get, post } from "../lib/api";
import type { CommissionBase, PayInput, PayInputKind, PayInputStatus, Worker } from "../lib/types";
import { Plus } from "lucide-react";
import { Button, Drawer, ErrorBanner, Field, FilterBar, PageHeader, StatusBadge, Table } from "../components/ui";
import { can, fmtDay, fmtMoney, isoDay, useMe } from "./TimeEntriesPage";
import { workerName } from "./WorkersPage";
import { dollarsToCents, labelOf } from "./PayRunsPage";

type KindChoice = PayInputKind["type"];
const KIND_CHOICES: { value: KindChoice; label: string }[] = [
  { value: "commission_sale", label: "Commission sale" },
  { value: "units", label: "Units" },
  { value: "bonus", label: "Bonus" },
  { value: "reimbursement", label: "Reimbursement" },
  { value: "adjustment", label: "Adjustment" },
];
const STATUS_FILTERS: (PayInputStatus | "")[] = ["submitted", "approved", "rejected", "included", ""];

/** One line of text describing an input's kind. */
export function describeKind(k: PayInputKind): string {
  switch (k.type) {
    case "commission_sale":
      return `Commission sale (${k.basis}) · ${k.reference}`;
    case "units":
      return `${k.quantity} ${k.unit_label}`;
    case "bonus":
      return k.discretionary ? "Bonus (discretionary)" : "Bonus";
    case "reimbursement":
      return `Reimbursement · ${k.category}`;
    case "adjustment":
      return "Adjustment";
  }
}

interface InputForm {
  workerId: string;
  date: string;
  kind: KindChoice;
  basis: CommissionBase;
  revenue: string;
  reference: string;
  quantity: string;
  unitLabel: string;
  discretionary: boolean;
  category: string;
  amount: string;
  note: string;
}

const emptyForm = (): InputForm => ({
  workerId: "",
  date: isoDay(),
  kind: "commission_sale",
  basis: "booked",
  revenue: "",
  reference: "",
  quantity: "",
  unitLabel: "",
  discretionary: false,
  category: "",
  amount: "",
  note: "",
});

/** The request body for the form, or a message for the first problem found. */
function buildInput(f: InputForm): { body: { worker_id: string; date: string; kind: PayInputKind; amount: number | null; note: string | null } } | { error: string } {
  const note = f.note.trim() === "" ? null : f.note.trim();
  const amount = dollarsToCents(f.amount);
  const revenue = dollarsToCents(f.revenue);
  if (Number.isNaN(amount) || Number.isNaN(revenue)) return { error: "Amounts must be dollar numbers, such as 125.00." };
  switch (f.kind) {
    case "commission_sale":
      if (revenue === null) return { error: "Enter the sale's revenue." };
      return {
        body: {
          worker_id: f.workerId,
          date: f.date,
          kind: { type: "commission_sale", basis: f.basis, revenue, reference: f.reference.trim() },
          amount: null,
          note,
        },
      };
    case "units": {
      const quantity = Number(f.quantity);
      if (!Number.isInteger(quantity)) return { error: "Enter a whole number of units." };
      return {
        body: {
          worker_id: f.workerId,
          date: f.date,
          kind: { type: "units", role_id: null, quantity, unit_label: f.unitLabel.trim() },
          amount: null,
          note,
        },
      };
    }
    case "bonus":
      return {
        body: { worker_id: f.workerId, date: f.date, kind: { type: "bonus", discretionary: f.discretionary }, amount, note },
      };
    case "reimbursement":
      return {
        body: { worker_id: f.workerId, date: f.date, kind: { type: "reimbursement", category: f.category.trim() }, amount, note },
      };
    case "adjustment":
      return { body: { worker_id: f.workerId, date: f.date, kind: { type: "adjustment" }, amount, note } };
  }
}

export function PayInputsPage() {
  const qc = useQueryClient();
  const me = useMe();
  const canManage = can(me.data, "payManage");
  const canRead = can(me.data, "payRead");

  const [status, setStatus] = useState<PayInputStatus | "">("submitted");
  const [form, setForm] = useState<InputForm>(emptyForm);
  const [formError, setFormError] = useState<string | null>(null);
  const [open, setOpen] = useState(false);

  const workers = useQuery({ queryKey: ["workers"], queryFn: () => get<Worker[]>("/workers"), enabled: canRead || canManage });
  const inputs = useQuery({
    queryKey: ["pay-inputs", status],
    queryFn: () => get<PayInput[]>(`/pay-inputs${status ? `?status=${status}` : ""}`),
    enabled: canRead,
  });

  const decide = useMutation({
    mutationFn: ({ id, decision }: { id: string; decision: "approve" | "reject" }) =>
      post<PayInput>(`/pay-inputs/${id}/${decision}`, {}),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["pay-inputs"] }),
  });

  const add = useMutation({
    mutationFn: (body: { worker_id: string; date: string; kind: PayInputKind; amount: number | null; note: string | null }) =>
      post<PayInput>("/pay-inputs", body),
    onSuccess: () => {
      setForm(emptyForm());
      setFormError(null);
      setOpen(false);
      qc.invalidateQueries({ queryKey: ["pay-inputs"] });
    },
  });

  const nameOf = (id: string) => {
    const w = workers.data?.find((x) => x.id === id);
    return w ? workerName(w) : id;
  };
  const amountOf = (p: PayInput) => {
    if (p.amount !== null) return fmtMoney(p.amount);
    if (p.kind.type === "commission_sale") return `Revenue ${fmtMoney(p.kind.revenue)}`;
    return "—";
  };

  const submit = () => {
    const built = buildInput(form);
    if ("error" in built) {
      setFormError(built.error);
      return;
    }
    setFormError(null);
    add.mutate(built.body);
  };

  const closeDrawer = () => {
    setOpen(false);
    setForm(emptyForm());
    setFormError(null);
    add.reset();
  };

  const set = <K extends keyof InputForm>(key: K, value: InputForm[K]) => setForm((f) => ({ ...f, [key]: value }));
  const err = add.error instanceof ApiError ? add.error : null;
  const kind = form.kind;

  return (
    <>
      <PageHeader
        title="Pay inputs"
        description="Commissions, units, bonuses, reimbursements and adjustments for payroll."
        action={canManage ? <Button icon={Plus} onClick={() => setOpen(true)}>Add pay input</Button> : undefined}
      />
      <ErrorBanner error={inputs.error ?? decide.error ?? workers.error} />

      {canRead && (
        <FilterBar>
          <Field label="Status">
            <select value={status} onChange={(e) => setStatus(e.target.value as PayInputStatus | "")}>
              {STATUS_FILTERS.map((s) => (
                <option key={s || "all"} value={s}>{s === "" ? "All statuses" : labelOf(s)}</option>
              ))}
            </select>
          </Field>
        </FilterBar>
      )}

      {inputs.isLoading ? (
        <p className="muted">Loading…</p>
      ) : (
        <Table<PayInput>
          rows={inputs.data ?? []}
          empty="No pay inputs match this filter."
          columns={[
            { header: "Date", cell: (p) => fmtDay(p.date) },
            { header: "Worker", cell: (p) => nameOf(p.worker_id) },
            { header: "Kind", cell: (p) => describeKind(p.kind) },
            { header: "Amount", align: "right", cell: (p) => amountOf(p) },
            { header: "Note", cell: (p) => p.note ?? "—" },
            { header: "Status", cell: (p) => <StatusBadge status={p.status} /> },
            {
              header: "",
              key: "actions",
              cell: (p) =>
                canManage && p.status === "submitted" ? (
                  <div className="row-actions">
                    <button className="link" onClick={() => decide.mutate({ id: p.id, decision: "approve" })} disabled={decide.isPending}>
                      Approve
                    </button>
                    <button className="link danger" onClick={() => decide.mutate({ id: p.id, decision: "reject" })} disabled={decide.isPending}>
                      Reject
                    </button>
                  </div>
                ) : null,
            },
          ]}
        />
      )}

      {canManage && (
        <Drawer open={open} onClose={closeDrawer} title="Add pay input">
        <form
          className="form"
          onSubmit={(e) => {
            e.preventDefault();
            submit();
          }}
        >
          {(formError || (err && !err.fields.length)) && <ErrorBanner error={formError ?? err} />}
          <div className="row">
            <Field label="Worker" error={err?.field("worker_id")}>
              <select value={form.workerId} onChange={(e) => set("workerId", e.target.value)}>
                <option value="">Choose a worker</option>
                {(workers.data ?? []).map((w) => (
                  <option key={w.id} value={w.id}>{workerName(w)}</option>
                ))}
              </select>
            </Field>
            <Field label="Date" error={err?.field("date")}>
              <input type="date" value={form.date} onChange={(e) => set("date", e.target.value)} />
            </Field>
            <Field label="Kind" error={err?.field("kind")}>
              <select value={kind} onChange={(e) => set("kind", e.target.value as KindChoice)}>
                {KIND_CHOICES.map((k) => (
                  <option key={k.value} value={k.value}>{k.label}</option>
                ))}
              </select>
            </Field>
          </div>

          {kind === "commission_sale" && (
            <div className="row">
              <Field label="Basis">
                <select value={form.basis} onChange={(e) => set("basis", e.target.value as CommissionBase)}>
                  <option value="booked">Booked</option>
                  <option value="collected">Collected</option>
                </select>
              </Field>
              <Field label="Revenue ($)" error={err?.field("kind")}>
                <input inputMode="decimal" value={form.revenue} onChange={(e) => set("revenue", e.target.value)} />
              </Field>
              <Field label="Invoice or booking reference">
                <input value={form.reference} onChange={(e) => set("reference", e.target.value)} />
              </Field>
            </div>
          )}

          {kind === "units" && (
            <div className="row">
              <Field label="Quantity">
                <input inputMode="numeric" value={form.quantity} onChange={(e) => set("quantity", e.target.value)} />
              </Field>
              <Field label="Unit label" error={err?.field("kind")}>
                <input placeholder="classes" value={form.unitLabel} onChange={(e) => set("unitLabel", e.target.value)} />
              </Field>
            </div>
          )}

          {kind === "bonus" && (
            <label className="field check">
              <input type="checkbox" checked={form.discretionary} onChange={(e) => set("discretionary", e.target.checked)} />
              <span>Discretionary (needs a note)</span>
            </label>
          )}

          {kind === "reimbursement" && (
            <Field label="Category" error={err?.field("kind")}>
              <input value={form.category} onChange={(e) => set("category", e.target.value)} />
            </Field>
          )}

          {kind !== "commission_sale" && kind !== "units" && (
            <Field label="Amount ($)" error={err?.field("amount")}>
              <input inputMode="decimal" value={form.amount} onChange={(e) => set("amount", e.target.value)} />
            </Field>
          )}

          <Field label={kind === "adjustment" ? "Note (required)" : "Note"} error={err?.field("note")}>
            <input value={form.note} onChange={(e) => set("note", e.target.value)} />
          </Field>
          <div className="form-actions">
            <button type="submit" disabled={add.isPending || form.workerId === ""}>
              Add input
            </button>
            <Button variant="secondary" onClick={closeDrawer}>Cancel</Button>
          </div>
        </form>
        </Drawer>
      )}
    </>
  );
}
