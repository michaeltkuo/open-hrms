/** Pay runs (WP-412): list runs with their period, status and totals, and create a run for a pay period. Also exports
 * the WP-412 helpers the other pay pages share: period labels, authenticated file downloads, and earning-type labels.
 * Needs pay read to list; creating a run needs pay manage. The API still decides. */
import { useState } from "react";
import { Link } from "react-router-dom";
import { useMutation, useQueries, useQuery, useQueryClient } from "@tanstack/react-query";
import { ApiError, getToken, get, post } from "../lib/api";
import type { FieldError } from "../lib/api";
import type { LegalEmployer, PayEarningType, PayRun, PayRunStatus, PaySchedule, PayPeriod, Uuid } from "../lib/types";
import { Plus } from "lucide-react";
import { Button, Drawer, ErrorBanner, Field, FilterBar, PageHeader, StatusBadge, Table, humanize } from "../components/ui";
import { can, fmtDay, fmtMoney, useMe } from "./TimeEntriesPage";

export const PAY_RUN_STATUSES: PayRunStatus[] = ["draft", "review", "locked", "exported"];

/** Every earning type, in declaration order (crates/core/src/pay_calc.rs EarningType). */
export const EARNING_TYPES: PayEarningType[] = [
  "regular",
  "overtime",
  "per_event",
  "per_shift",
  "daily",
  "salary",
  "project_fee",
  "per_unit",
  "commission",
  "bonus",
  "reimbursement",
  "time_off_paid",
  "holiday",
  "adjustment",
  "minimum_wage_make_up",
  "retro",
];

/** A snake_case API word as a label, e.g. `time_off_paid` → `Time off paid`. */
export const labelOf = humanize;

/** "Mon, Jan 4, 2027 – Fri, Jan 15, 2027 (paid Mon, Jan 20, 2027)". */
export const periodLabel = (p: PayPeriod) => `${fmtDay(p.start_date)} – ${fmtDay(p.end_date)} (paid ${fmtDay(p.pay_date)})`;

/** Dollars typed in a form (e.g. "12.5") to cents. Returns null for blank, and NaN for text that is not a number. */
export function dollarsToCents(s: string): number | null {
  const t = s.trim();
  if (t === "") return null;
  const n = Number(t);
  return Number.isFinite(n) ? Math.round(n * 100) : NaN;
}

/** Fetches a file with the bearer token (a plain link cannot send it). Returns the bytes and the server's file name. */
export async function fetchFile(path: string, fallbackName: string): Promise<{ blob: Blob; filename: string }> {
  const token = getToken();
  const res = await fetch(`/api/v1${path}`, { headers: token ? { authorization: `Bearer ${token}` } : {} });
  if (!res.ok) {
    const data = (await res.json().catch(() => null)) as { error?: { code?: string; message?: string; fields?: FieldError[] } } | null;
    throw new ApiError(res.status, data?.error?.code ?? "unknown", data?.error?.message ?? res.statusText, data?.error?.fields ?? []);
  }
  const disposition = res.headers.get("content-disposition") ?? "";
  const match = /filename="([^"]+)"/.exec(disposition);
  return { blob: await res.blob(), filename: match ? match[1] : fallbackName };
}

/** Saves bytes as a download. */
export function saveBlob(blob: Blob, filename: string) {
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = filename;
  document.body.appendChild(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}

/** Every pay period of every schedule, around this year, and a lookup by period id. Needs pay read. */
export function usePayPeriodIndex(enabled: boolean) {
  const year = new Date().getFullYear();
  const schedules = useQuery({
    queryKey: ["pay-schedules"],
    queryFn: () => get<PaySchedule[]>("/pay-schedules"),
    enabled,
  });
  const periodQueries = useQueries({
    queries: (schedules.data ?? []).map((s) => ({
      queryKey: ["pay-schedule-periods", s.id, year],
      queryFn: () => get<PayPeriod[]>(`/pay-schedules/${s.id}/periods?from=${year - 1}-01-01&to=${year + 1}-12-31`),
      enabled,
    })),
  });
  const periods = periodQueries.flatMap((q) => q.data ?? []);
  const byId = new Map(periods.map((p) => [p.id, p]));
  return { schedules, periods, byId, error: schedules.error ?? periodQueries.find((q) => q.error)?.error ?? null };
}

export function PayRunsPage() {
  const qc = useQueryClient();
  const me = useMe();
  const canManage = can(me.data, "payManage");
  const canRead = can(me.data, "payRead");

  const [status, setStatus] = useState<PayRunStatus | "">("");
  const [scheduleId, setScheduleId] = useState<Uuid | "">("");
  const [periodId, setPeriodId] = useState<Uuid | "">("");
  const [notes, setNotes] = useState("");
  const [open, setOpen] = useState(false);

  const index = usePayPeriodIndex(canRead);
  const employers = useQuery({ queryKey: ["legal-employers"], queryFn: () => get<LegalEmployer[]>("/legal-employers") });
  const runs = useQuery({
    queryKey: ["pay-runs", status],
    queryFn: () => get<PayRun[]>(`/pay-runs${status ? `?status=${status}` : ""}`),
    enabled: canRead,
  });

  const create = useMutation({
    mutationFn: () => post<PayRun>("/pay-runs", { pay_period_id: periodId, notes: notes.trim() === "" ? null : notes }),
    onSuccess: () => {
      setPeriodId("");
      setNotes("");
      setOpen(false);
      qc.invalidateQueries({ queryKey: ["pay-runs"] });
    },
  });

  const err = create.error instanceof ApiError ? create.error : null;
  const employerName = (id: Uuid) => employers.data?.find((e) => e.id === id)?.name ?? "—";
  const periodOf = (id: Uuid) => {
    const p = index.byId.get(id);
    return p ? periodLabel(p) : id;
  };
  const closeDrawer = () => {
    setOpen(false);
    create.reset();
  };
  const schedulePeriods = index.periods.filter((p) => p.schedule_id === scheduleId);

  return (
    <>
      <PageHeader
        title="Pay runs"
        description={canManage || !canRead ? "Review, lock and export payroll for each pay period." : "Pay runs are created by a payroll admin."}
        action={canManage ? <Button icon={Plus} onClick={() => setOpen(true)}>Create pay run</Button> : undefined}
      />
      <ErrorBanner error={runs.error ?? index.error ?? employers.error} />

      <FilterBar>
        <Field label="Status">
          <select value={status} onChange={(e) => setStatus(e.target.value as PayRunStatus | "")}>
            <option value="">All statuses</option>
            {PAY_RUN_STATUSES.map((s) => (
              <option key={s} value={s}>{labelOf(s)}</option>
            ))}
          </select>
        </Field>
      </FilterBar>

      {runs.isLoading ? (
        <p className="muted">Loading…</p>
      ) : (
        <Table<PayRun>
          rows={runs.data ?? []}
          empty={canManage ? "No pay runs yet. Create one for a pay period." : "No pay runs yet."}
          emptyAction={canManage ? <Button variant="secondary" icon={Plus} onClick={() => setOpen(true)}>Create pay run</Button> : undefined}
          columns={[
            { header: "Pay period", cell: (r) => periodOf(r.pay_period_id) },
            { header: "Legal employer", cell: (r) => employerName(r.legal_employer_id) },
            { header: "Status", cell: (r) => <StatusBadge status={r.status} /> },
            { header: "Workers", align: "right", cell: (r) => r.worker_count },
            { header: "Gross", align: "right", cell: (r) => fmtMoney(r.gross_total) },
            { header: "", key: "open", cell: (r) => <div className="row-actions"><Link to={`/pay-runs/${r.id}`}>Open</Link></div> },
          ]}
        />
      )}

      {canManage && (
        <Drawer open={open} onClose={closeDrawer} title="Create pay run">
          <form
            className="form"
            onSubmit={(e) => {
              e.preventDefault();
              create.mutate();
            }}
          >
            {err && !err.fields.length && <ErrorBanner error={err} />}
            <Field label="Pay schedule">
              <select
                value={scheduleId}
                onChange={(e) => {
                  setScheduleId(e.target.value);
                  setPeriodId("");
                }}
              >
                <option value="">Choose a schedule</option>
                {(index.schedules.data ?? []).map((s) => (
                  <option key={s.id} value={s.id}>{s.name}</option>
                ))}
              </select>
            </Field>
            <Field label="Pay period" error={err?.field("pay_period_id")}>
              <select value={periodId} onChange={(e) => setPeriodId(e.target.value)} disabled={scheduleId === ""}>
                <option value="">Choose a period</option>
                {schedulePeriods.map((p) => (
                  <option key={p.id} value={p.id}>{periodLabel(p)}</option>
                ))}
              </select>
            </Field>
            <Field label="Notes (optional)" error={err?.field("notes")}>
              <input value={notes} onChange={(e) => setNotes(e.target.value)} />
            </Field>
            <div className="form-actions">
              <button type="submit" disabled={periodId === "" || create.isPending}>
                Create pay run
              </button>
              <Button variant="secondary" onClick={closeDrawer}>Cancel</Button>
            </div>
          </form>
        </Drawer>
      )}
    </>
  );
}
