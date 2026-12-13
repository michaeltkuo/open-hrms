/** Time off helpers and the worker page panel: balances by type, the ledger, and an HR "Adjust" form (WP-411).
 * The helpers (current-user permissions, hour formatting, shared queries) are exported for the time off pages. */
import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { get, post, ApiError } from "../lib/api";
import type { AccessRole, AdjustBalance, CurrentUser, LedgerEntry, TimeOffType, TypeBalance } from "../lib/types";
import { SlidersHorizontal } from "lucide-react";
import { Button, Drawer, ErrorBanner, Field, FilterBar, Section, Table } from "./ui";

const APPROVE_ROLES: AccessRole[] = ["owner", "hr_admin", "manager"];
const CONFIGURE_ROLES: AccessRole[] = ["owner", "hr_admin"];

/** The signed-in account (GET /me). Used to hide actions the API would forbid. */
export function useCurrentUser() {
  return useQuery({ queryKey: ["me"], queryFn: () => get<CurrentUser>("/me") });
}

/** Mirrors `TimeOffApprove` in crates/core/src/auth.rs: approve, deny and see the team calendar. */
export const canApproveTimeOff = (u: CurrentUser | undefined) => !!u && u.roles.some((r) => APPROVE_ROLES.includes(r));

/** Mirrors `TimeOffConfigure`: manage types, policies, holidays and balance adjustments. */
export const canConfigureTimeOff = (u: CurrentUser | undefined) => !!u && u.roles.some((r) => CONFIGURE_ROLES.includes(r));

/** Only the owner may approve a request that overdraws a balance (`allow_negative`). */
export const isOwner = (u: CurrentUser | undefined) => !!u && u.roles.includes("owner");

/** Minutes as hours with two decimals, e.g. 90 -> "1.50". */
export const hours = (minutes: number) => (minutes / 60).toFixed(2);

/** Signed hours for ledger lines, e.g. -480 -> "-8.00", 60 -> "+1.00". */
export const signedHours = (minutes: number) => (minutes > 0 ? "+" : "") + hours(minutes);

/** Converts an hours input to whole minutes. Empty input is null. */
export const toMinutes = (value: string): number | null => (value.trim() === "" ? null : Math.round(Number(value) * 60));

/** Message for a failed request. Field errors are joined so the user sees every problem. */
export function errorText(e: unknown): string {
  if (e instanceof ApiError) {
    const fields = e.fields.map((f) => f.message).join("; ");
    return fields || e.message;
  }
  return String(e);
}

export const TYPES_KEY = ["time-off-types"] as const;

/** All time off types, including inactive ones. */
export function useTimeOffTypes() {
  return useQuery({ queryKey: TYPES_KEY, queryFn: () => get<TimeOffType[]>("/time-off/types") });
}

export const LEDGER_KIND_LABELS: Record<LedgerEntry["kind"], string> = {
  accrual: "Accrual",
  grant: "Grant",
  used: "Used",
  adjustment: "Adjustment",
  carryover: "Carryover",
  expired: "Expired",
};

/** Balances are readable by the worker, approvers and pay readers. The worker page hides its tab for anyone else. */
export const canReadTimeOff = (u: CurrentUser | undefined, workerId: string) =>
  !!u && (u.worker_id === workerId || canApproveTimeOff(u) || u.roles.includes("payroll_admin"));

/** Balances, ledger and the adjust form for one worker. Shown on the worker page. */
export function TimeOffPanel({ workerId }: { workerId: string }) {
  const qc = useQueryClient();
  const me = useCurrentUser();
  const types = useTimeOffTypes();
  const [ledgerTypeId, setLedgerTypeId] = useState("");
  const [adjustType, setAdjustType] = useState("");
  const [adjustHours, setAdjustHours] = useState("");
  const [adjustNote, setAdjustNote] = useState("");
  const [adjusting, setAdjusting] = useState(false);

  // Balances are readable by the worker, approvers and pay readers. Anyone else gets no panel.
  const canRead = canReadTimeOff(me.data, workerId);
  const configure = canConfigureTimeOff(me.data);

  const balances = useQuery({
    queryKey: ["time-off-balances", workerId],
    queryFn: () => get<TypeBalance[]>(`/workers/${workerId}/time-off/balances`),
    enabled: canRead,
  });

  const ledgerType = ledgerTypeId || types.data?.find((t) => t.tracks_balance)?.id || "";
  const ledger = useQuery({
    queryKey: ["time-off-ledger", workerId, ledgerType],
    queryFn: () => get<LedgerEntry[]>(`/workers/${workerId}/time-off/ledger?type_id=${ledgerType}`),
    enabled: canRead && ledgerType !== "",
  });

  const adjust = useMutation({
    mutationFn: (body: AdjustBalance) => post<LedgerEntry>(`/workers/${workerId}/time-off/adjust`, body),
    onSuccess: () => {
      setAdjustHours("");
      setAdjustNote("");
      setAdjusting(false);
      qc.invalidateQueries({ queryKey: ["time-off-balances", workerId] });
      qc.invalidateQueries({ queryKey: ["time-off-ledger", workerId] });
    },
  });

  if (!canRead) return null;

  const minutes = toMinutes(adjustHours);
  const activeAdjustType = adjustType || ledgerType;
  const canSubmitAdjust = configure && activeAdjustType !== "" && minutes !== null && minutes !== 0 && adjustNote.trim() !== "";

  const trackedTypes = types.data?.filter((t) => t.tracks_balance) ?? [];
  const closeAdjust = () => {
    setAdjusting(false);
    adjust.reset();
  };

  return (
    <div className="stack">
      <ErrorBanner error={balances.error ?? ledger.error ?? types.error} />

      <Section
        title="Balances"
        action={configure && trackedTypes.length > 0 && (
          <Button variant="secondary" size="sm" icon={SlidersHorizontal} onClick={() => setAdjusting(true)}>Adjust balance</Button>
        )}
      >
        <Table
          rows={balances.data ?? []}
          empty="No balances are tracked for this worker."
          columns={[
            { header: "Type", cell: (b: TypeBalance) => b.type.name },
            { header: "Balance (hours)", align: "right", cell: (b: TypeBalance) => hours(b.balance_minutes) },
          ]}
        />
      </Section>

      {trackedTypes.length > 0 && (
        <Section title="Ledger">
          <FilterBar>
            <Field label="Type">
              <select value={ledgerType} onChange={(e) => setLedgerTypeId(e.target.value)}>
                {trackedTypes.map((t) => (
                  <option key={t.id} value={t.id}>{t.name}</option>
                ))}
              </select>
            </Field>
          </FilterBar>
          <Table
            rows={ledger.data ?? []}
            empty="No ledger entries for this type yet."
            columns={[
              { header: "Date", cell: (l: LedgerEntry) => l.date },
              { header: "Kind", cell: (l: LedgerEntry) => LEDGER_KIND_LABELS[l.kind] },
              { header: "Hours", align: "right", cell: (l: LedgerEntry) => signedHours(l.minutes) },
              { header: "Note", cell: (l: LedgerEntry) => l.note ?? "—" },
            ]}
          />
        </Section>
      )}

      {configure && (
        <Drawer open={adjusting} onClose={closeAdjust} title="Adjust balance">
          <form
            className="form"
            onSubmit={(e) => {
              e.preventDefault();
              if (!canSubmitAdjust || minutes === null) return;
              adjust.mutate({ type_id: activeAdjustType, minutes, note: adjustNote.trim() });
            }}
          >
            <ErrorBanner error={adjust.error} />
            <div className="row">
              <Field label="Type">
                <select value={activeAdjustType} onChange={(e) => setAdjustType(e.target.value)}>
                  {trackedTypes.map((t) => (
                    <option key={t.id} value={t.id}>{t.name}</option>
                  ))}
                </select>
              </Field>
              <Field label="Hours" hint="Negative to remove.">
                <input type="number" step="0.25" value={adjustHours} onChange={(e) => setAdjustHours(e.target.value)} />
              </Field>
            </div>
            <Field label="Reason (required)">
              <input value={adjustNote} onChange={(e) => setAdjustNote(e.target.value)} maxLength={500} />
            </Field>
            <div className="form-actions">
              <button type="submit" disabled={!canSubmitAdjust || adjust.isPending}>Adjust</button>
              <Button variant="secondary" onClick={closeAdjust}>Cancel</Button>
            </div>
          </form>
        </Drawer>
      )}
    </div>
  );
}
