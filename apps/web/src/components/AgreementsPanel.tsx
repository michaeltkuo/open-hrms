/** Compensation agreements on the worker page: current terms, history, and a form for a new version. Built by WP-214. */
import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ApiError, get, post } from "../lib/api";
import type {
  Agreement,
  AgreementCreated,
  AgreementWarning,
  CommissionBase,
  JobRole,
  NewAgreement,
  PayLineBasis,
  AgreementLineInput,
} from "../lib/types";
import { Plus } from "lucide-react";
import { Alert, Button, Drawer, Field, Section, StatusBadge, Table } from "./ui";

const BASES: { value: PayLineBasis; label: string }[] = [
  { value: "hourly", label: "Hourly" },
  { value: "per_event", label: "Per event" },
  { value: "per_shift", label: "Per shift" },
  { value: "daily", label: "Daily" },
  { value: "salary", label: "Salary" },
  { value: "project_fee", label: "Project fee" },
  { value: "per_unit", label: "Per unit" },
  { value: "commission", label: "Commission" },
];

const basisLabel = (b: PayLineBasis) => BASES.find((x) => x.value === b)?.label ?? b;

/** One pay line as the form holds it. Money is typed in dollars; percent for commission. */
interface LineForm {
  roleId: string;
  basis: PayLineBasis;
  amount: string;
  unitLabel: string;
  commissionPercent: string;
  commissionBase: CommissionBase;
  overtimeEligible: boolean;
}

const newLine = (basis: PayLineBasis): LineForm => ({
  roleId: "",
  basis,
  amount: "",
  unitLabel: "",
  commissionPercent: "",
  commissionBase: "booked",
  overtimeEligible: false,
});

/** Dollars typed by the user to integer cents. Non-numbers become 0, which validation rejects. */
const toCents = (dollars: string): number => {
  const n = parseFloat(dollars);
  return Number.isFinite(n) ? Math.round(n * 100) : 0;
};

/** Integer cents to a US dollar string. */
const money = (cents: number) => (cents / 100).toLocaleString("en-US", { style: "currency", currency: "USD" });

/** Today's date as "YYYY-MM-DD" in the user's local time. */
const today = () => {
  const d = new Date();
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
};

/** Form line to the API body. Fields that do not apply to the basis are sent as null. */
function toInput(l: LineForm): AgreementLineInput {
  const commission = l.basis === "commission";
  return {
    role_id: l.roleId || null,
    basis: l.basis,
    // A commission line has no fixed amount; the rate is in commission_bps.
    amount: commission ? 0 : toCents(l.amount),
    unit_label: l.basis === "per_unit" ? l.unitLabel.trim() : null,
    commission_bps: commission ? Math.round(parseFloat(l.commissionPercent) * 100) : null,
    commission_base: commission ? l.commissionBase : null,
    draw: null,
    overtime_eligible: l.overtimeEligible,
    description: null,
  };
}

/** A yellow-box sentence for one warning. `line` is 0-based, so the text says "Line N" from 1. */
function warningText(w: AgreementWarning): string {
  const n = w.line + 1;
  switch (w.kind) {
    case "below_minimum_wage":
      return `Line ${n}: the hourly rate is below the minimum wage of ${money(w.minimum)}.`;
    case "needs_overtime_handling":
      return `Line ${n}: a non-exempt employee is paid per event, shift, day or project without overtime eligibility.`;
    case "employee_basis_for_contractor":
      return `Line ${n}: a contractor on a salary basis implies employee status.`;
    default: {
      const unreachable: never = w;
      return String(unreachable);
    }
  }
}

/** The amount shown for a saved line, with its unit or commission rate. */
function lineAmount(l: Agreement["lines"][number]): string {
  if (l.basis === "commission") {
    const pct = l.commission_bps === null ? "—" : `${(l.commission_bps / 100).toFixed(2)}%`;
    return `${pct} of ${l.commission_base ?? "—"} sales`;
  }
  const unit = l.basis === "per_unit" && l.unit_label ? ` per ${l.unit_label}` : "";
  return `${money(l.amount)}${unit}`;
}

export function AgreementsPanel({ workerId, workerType }: { workerId: string; workerType: string }) {
  const qc = useQueryClient();
  const history = useQuery({
    queryKey: ["agreements", workerId],
    queryFn: () => get<Agreement[]>(`/workers/${workerId}/agreements`),
  });
  const roles = useQuery({ queryKey: ["job-roles"], queryFn: () => get<JobRole[]>("/job-roles") });

  const defaultBasis: PayLineBasis = workerType === "contractor" ? "project_fee" : "hourly";
  const [effectiveDate, setEffectiveDate] = useState(today());
  const [lines, setLines] = useState<LineForm[]>([newLine(defaultBasis)]);
  const [warnings, setWarnings] = useState<AgreementWarning[]>([]);
  const [saved, setSaved] = useState<string | null>(null);
  const [open, setOpen] = useState(false);

  const agreements = history.data ?? [];
  const todayStr = today();
  // The current version is the newest one already in effect today; history shows every version.
  const current = [...agreements]
    .filter((a) => a.effective_date <= todayStr)
    .sort((a, b) => (a.effective_date === b.effective_date ? b.version - a.version : a.effective_date < b.effective_date ? 1 : -1))[0];
  const roleName = (id: string | null) => {
    if (!id) return "Default (any role)";
    return roles.data?.find((r) => r.id === id)?.name ?? "Unknown role";
  };

  const create = useMutation({
    mutationFn: () => {
      const body: NewAgreement = { effective_date: effectiveDate, lines: lines.map(toInput), notes: null };
      return post<AgreementCreated>(`/workers/${workerId}/agreements`, body);
    },
    onSuccess: (res) => {
      setWarnings(res.warnings);
      setSaved(`Saved version ${res.agreement.version}, effective ${res.agreement.effective_date}.`);
      setLines([newLine(defaultBasis)]);
      setOpen(false);
      qc.invalidateQueries({ queryKey: ["agreements", workerId] });
    },
  });

  const err = create.error instanceof ApiError ? create.error : null;
  const setLine = (i: number, patch: Partial<LineForm>) =>
    setLines(lines.map((l, idx) => (idx === i ? { ...l, ...patch } : l)));

  const close = () => {
    setOpen(false);
    create.reset();
  };

  return (
    <div className="stack">
      {warnings.length > 0 && (
        <Alert tone="warning" title="Warnings (saved anyway)">
          <ul>
            {warnings.map((w, i) => (
              <li key={i}>{warningText(w)}</li>
            ))}
          </ul>
        </Alert>
      )}
      {saved && <Alert tone="success">{saved}</Alert>}

      <Section
        title="Compensation"
        description={current ? `Current version ${current.version}, effective ${current.effective_date}.` : undefined}
        action={
          <Button
            variant="secondary"
            size="sm"
            icon={Plus}
            onClick={() => {
              setSaved(null);
              setWarnings([]);
              setOpen(true);
            }}
          >
            New version
          </Button>
        }
      >
        <Table
          rows={current?.lines ?? []}
          empty={current ? "No pay lines." : "No compensation agreement in effect today."}
          columns={[
            { header: "Role", cell: (l) => roleName(l.role_id) },
            { header: "Basis", cell: (l) => basisLabel(l.basis) },
            { header: "Amount", align: "right", cell: (l) => lineAmount(l) },
            {
              header: "Overtime eligible",
              cell: (l) => <StatusBadge status={l.overtime_eligible ? "yes" : "no"} label={l.overtime_eligible ? "Yes" : "No"} />,
            },
          ]}
        />
      </Section>

      <Section title="History">
        <Table
          rows={[...agreements].sort((a, b) => b.version - a.version)}
          empty="No agreement versions yet."
          columns={[
            { header: "Version", align: "right", cell: (a) => a.version },
            { header: "Effective", cell: (a) => a.effective_date },
            { header: "Pay lines", align: "right", cell: (a) => a.lines.length },
            { header: "Recorded", cell: (a) => new Date(a.created_at).toLocaleString("en-US") },
          ]}
        />
      </Section>

      <Drawer open={open} onClose={close} title="New compensation version" wide>
        <form
          className="form"
          onSubmit={(e) => {
            e.preventDefault();
            setSaved(null);
            setWarnings([]);
            create.mutate();
          }}
        >
          {err && <Alert tone="danger">{err.message}</Alert>}
          {err && err.fields.length > 0 && (
            <ul className="error">
              {err.fields.map((f) => (
                <li key={`${f.field}-${f.message}`}>
                  {f.field}: {f.message}
                </li>
              ))}
            </ul>
          )}
          <Field label="Effective date">
            <input type="date" value={effectiveDate} onChange={(e) => setEffectiveDate(e.target.value)} />
          </Field>

          {lines.map((l, i) => (
            <fieldset key={i} className="checks">
              <legend>Pay line {i + 1}</legend>
              <Field label="Job role">
                <select value={l.roleId} onChange={(e) => setLine(i, { roleId: e.target.value })}>
                  <option value="">Default (any role)</option>
                  {(roles.data ?? []).map((r) => (
                    <option key={r.id} value={r.id}>
                      {r.name}
                    </option>
                  ))}
                </select>
              </Field>
              <Field label="Basis">
                <select value={l.basis} onChange={(e) => setLine(i, { basis: e.target.value as PayLineBasis })}>
                  {BASES.map((b) => (
                    <option key={b.value} value={b.value}>
                      {b.label}
                    </option>
                  ))}
                </select>
              </Field>
              {l.basis === "commission" ? (
                <>
                  <Field label="Commission (%)">
                    <input
                      inputMode="decimal"
                      value={l.commissionPercent}
                      onChange={(e) => setLine(i, { commissionPercent: e.target.value })}
                    />
                  </Field>
                  <Field label="Commission base">
                    <select value={l.commissionBase} onChange={(e) => setLine(i, { commissionBase: e.target.value as CommissionBase })}>
                      <option value="booked">Booked sales</option>
                      <option value="collected">Collected sales</option>
                    </select>
                  </Field>
                </>
              ) : (
                <Field label={l.basis === "per_unit" ? "Rate ($ per unit)" : "Amount ($)"}>
                  <input inputMode="decimal" value={l.amount} onChange={(e) => setLine(i, { amount: e.target.value })} />
                </Field>
              )}
              {l.basis === "per_unit" && (
                <Field label="Unit label">
                  <input placeholder="e.g. piece, mile" value={l.unitLabel} onChange={(e) => setLine(i, { unitLabel: e.target.value })} />
                </Field>
              )}
              <label className="field check">
                <input
                  type="checkbox"
                  checked={l.overtimeEligible}
                  onChange={(e) => setLine(i, { overtimeEligible: e.target.checked })}
                />
                <span>Overtime eligible</span>
              </label>
              {lines.length > 1 && (
                <button type="button" className="link" onClick={() => setLines(lines.filter((_, idx) => idx !== i))}>
                  Remove line
                </button>
              )}
            </fieldset>
          ))}
          <div>
            <Button
              variant="secondary"
              size="sm"
              icon={Plus}
              disabled={lines.length >= 20}
              onClick={() => setLines([...lines, newLine(defaultBasis)])}
            >
              Add pay line
            </Button>
          </div>
          <div className="form-actions">
            <button type="submit" disabled={create.isPending}>
              Save new version
            </button>
            <Button variant="secondary" onClick={close}>Cancel</Button>
          </div>
        </form>
      </Drawer>
    </div>
  );
}
