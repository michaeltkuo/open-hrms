/** Time entries (WP-312): filter by worker and date range, add a manual entry for a missed punch, edit or void
 * an entry (reason required), and view its history. Also exports the WP-312 helpers the other time, pay and
 * webhook pages share: the signed-in user, the permission mirror, and money, hour and time formatting. */
import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ApiError, get, patch, post } from "../lib/api";
import type {
  AccessRole,
  Break,
  Cents,
  CurrentUser,
  EntryRevision,
  EntryView,
  JobRole,
  Minutes,
  NewTimeEntry,
  TimeEntry,
  TimeException,
  Uuid,
  UpdateTimeEntryInput,
  Worker,
} from "../lib/types";
import { Plus } from "lucide-react";
import { Button, Drawer, ErrorBanner, Field, FilterBar, PageHeader, StatusBadge, Table, humanize } from "../components/ui";
import { workerName } from "./WorkersPage";

// ---- shared helpers (WP-312) ----

/** Roles that hold each permission. Mirrors `Permission::granted_to` in crates/core/src/auth.rs. The API still decides. */
const PERMISSIONS: Record<Perm, AccessRole[]> = {
  timeRead: ["owner", "hr_admin", "payroll_admin", "manager", "accountant"],
  timeManage: ["owner", "hr_admin", "payroll_admin", "manager"],
  payRead: ["owner", "hr_admin", "payroll_admin", "accountant"],
  payManage: ["owner", "payroll_admin"],
  webhooksManage: ["owner"],
};

export type Perm = "timeRead" | "timeManage" | "payRead" | "payManage" | "webhooksManage";

/** Whether the signed-in user's roles hold `perm`. Used only to hide actions; the API enforces the rule. */
export function can(me: CurrentUser | undefined, perm: Perm): boolean {
  return me !== undefined && me.roles.some((r) => PERMISSIONS[perm].includes(r));
}

/** The signed-in user (`GET /me`). */
export function useMe() {
  return useQuery({ queryKey: ["me"], queryFn: () => get<CurrentUser>("/me") });
}

const usd = new Intl.NumberFormat("en-US", { style: "currency", currency: "USD" });

/** Cents to dollars, e.g. `$1,234.56`. */
export const fmtMoney = (c: Cents | null) => (c === null ? "—" : usd.format(c / 100));

/** Minutes to hours with two decimals, e.g. `7.50`. */
export const fmtHours = (m: Minutes | null) => (m === null ? "—" : (m / 60).toFixed(2));

/** A UTC instant shown as a local clock time. */
export const fmtTime = (iso: string | null) =>
  iso ? new Date(iso).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" }) : "—";

/** A UTC instant shown as local date and time. */
export const fmtDateTime = (iso: string | null) => (iso ? new Date(iso).toLocaleString() : "—");

/** A "YYYY-MM-DD" calendar date shown without a time-zone shift. */
export const fmtDay = (s: string | null) =>
  s ? new Date(`${s}T00:00:00`).toLocaleDateString(undefined, { weekday: "short", month: "short", day: "numeric", year: "numeric" }) : "—";

const pad = (n: number) => String(n).padStart(2, "0");

/** Local calendar date `offsetDays` from today, as "YYYY-MM-DD". */
export function isoDay(offsetDays = 0): string {
  const d = new Date();
  d.setDate(d.getDate() + offsetDays);
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
}

/** UTC instant to a local `datetime-local` value. */
export function toLocalInput(iso: string): string {
  const d = new Date(iso);
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}T${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

/** A `datetime-local` value to a UTC instant. Empty input stays empty. */
export const fromLocalInput = (v: string): string => (v ? new Date(v).toISOString() : "");

/** Total minutes of closed breaks. */
export function breakMinutes(breaks: Break[]): Minutes {
  return breaks.reduce((sum, b) => (b.end ? sum + Math.round((Date.parse(b.end) - Date.parse(b.start)) / 60000) : sum), 0);
}

/** Field-level message from a failed request, if any. */
export const fieldError = (err: unknown, name: string): string | undefined =>
  err instanceof ApiError ? err.field(name) : undefined;

export const EXCEPTION_LABELS: Record<TimeException, string> = {
  missed_punch: "Missed punch",
  overlap: "Overlaps another entry",
  long_shift: "Long shift",
  far_from_schedule: "Far from schedule",
  unscheduled: "Unscheduled",
};

const entryStatus = (e: TimeEntry) => (e.voided ? "voided" : e.locked ? "locked" : e.clock_out ? "closed" : "open");

const shiftSpan = (e: TimeEntry) => `${fmtTime(e.clock_in)} – ${e.clock_out ? fmtTime(e.clock_out) : "open"}`;

// ---- page ----

export function TimeEntriesPage() {
  const qc = useQueryClient();
  const me = useMe();
  const canManage = can(me.data, "timeManage");

  const [workerId, setWorkerId] = useState("");
  const [from, setFrom] = useState(isoDay(-30));
  const [to, setTo] = useState(isoDay());
  /** "new" adds a manual entry; an entry edits it; null shows only the table. */
  const [editing, setEditing] = useState<EntryView | "new" | null>(null);
  const [historyId, setHistoryId] = useState<Uuid | null>(null);

  const workers = useQuery({ queryKey: ["workers"], queryFn: () => get<Worker[]>("/workers") });
  const roles = useQuery({ queryKey: ["job-roles"], queryFn: () => get<JobRole[]>("/job-roles?include_inactive=true") });

  const params = new URLSearchParams({ from, to });
  if (workerId) params.set("worker_id", workerId);
  const entries = useQuery({
    queryKey: ["time-entries", workerId, from, to],
    queryFn: () => get<EntryView[]>(`/time-entries?${params.toString()}`),
  });

  const history = useQuery({
    queryKey: ["time-entry-history", historyId],
    queryFn: () => get<EntryRevision[]>(`/time-entries/${historyId}/history`),
    enabled: historyId !== null,
  });

  const nameOf = (id: Uuid) => {
    const w = workers.data?.find((x) => x.id === id);
    return w ? workerName(w) : "—";
  };

  const voidEntry = useMutation({
    mutationFn: (v: { id: Uuid; reason: string }) => post<EntryView>(`/time-entries/${v.id}/void`, { reason: v.reason }),
    onSuccess: () => {
      qc.invalidateQueries({ queryKey: ["time-entries"] });
      qc.invalidateQueries({ queryKey: ["time-entry-history"] });
    },
  });

  const onVoid = (e: EntryView) => {
    const reason = window.prompt("Why is this entry being voided?");
    if (!reason || reason.trim() === "") return;
    voidEntry.mutate({ id: e.entry.id, reason: reason.trim() });
  };

  return (
    <>
      <PageHeader
        title="Time entries"
        description="Clock-ins and outs by worker, with corrections and history."
        action={canManage ? <Button icon={Plus} onClick={() => setEditing("new")}>Add missed punch</Button> : undefined}
      />
      <FilterBar>
        <Field label="Worker">
          <select value={workerId} onChange={(e) => setWorkerId(e.target.value)}>
            <option value="">All workers</option>
            {(workers.data ?? []).map((w) => (
              <option key={w.id} value={w.id}>{workerName(w)}</option>
            ))}
          </select>
        </Field>
        <Field label="From">
          <input type="date" value={from} onChange={(e) => setFrom(e.target.value)} />
        </Field>
        <Field label="To">
          <input type="date" value={to} onChange={(e) => setTo(e.target.value)} />
        </Field>
      </FilterBar>

      <ErrorBanner error={entries.error ?? voidEntry.error} />

      <Drawer
        open={editing !== null && canManage}
        onClose={() => setEditing(null)}
        title={editing !== null && editing !== "new" ? "Edit time entry" : "Add missed punch"}
      >
        {editing !== null && (
          <EntryForm
            key={editing === "new" ? "new" : editing.entry.id}
            entry={editing === "new" ? undefined : editing}
            workers={workers.data ?? []}
            roles={roles.data ?? []}
            onClose={() => setEditing(null)}
          />
        )}
      </Drawer>

      {entries.isLoading ? (
        <p className="muted">Loading…</p>
      ) : (
        <Table<EntryView>
          rows={entries.data ?? []}
          empty="No time entries in this range."
          columns={[
            { header: "Worker", cell: (e) => nameOf(e.entry.worker_id) },
            { header: "Date", cell: (e) => fmtDay(e.entry.work_date) },
            { header: "In", cell: (e) => fmtTime(e.entry.clock_in) },
            { header: "Out", cell: (e) => (e.entry.clock_out ? fmtTime(e.entry.clock_out) : "open") },
            { header: "Breaks (h)", align: "right", cell: (e) => fmtHours(breakMinutes(e.entry.breaks)) },
            { header: "Total (h)", align: "right", cell: (e) => fmtHours(e.worked_minutes) },
            { header: "Source", cell: (e) => humanize(e.entry.source) },
            {
              header: "Status",
              cell: (e) => (
                <>
                  <StatusBadge status={entryStatus(e.entry)} />
                  {e.exceptions.length > 0 && (
                    <small className="error">
                      <br />
                      {e.exceptions.map((x) => EXCEPTION_LABELS[x]).join(", ")}
                    </small>
                  )}
                </>
              ),
            },
            {
              header: "",
              cell: (e) => (
                <div className="row-actions">
                  <button className="link" onClick={() => setHistoryId(e.entry.id)}>History</button>
                  {canManage && !e.entry.locked && !e.entry.voided && (
                    <>
                      <button className="link" onClick={() => setEditing(e)}>Edit</button>
                      <button className="link danger" onClick={() => onVoid(e)}>Void</button>
                    </>
                  )}
                </div>
              ),
            },
          ]}
        />
      )}

      <Drawer open={historyId !== null} onClose={() => setHistoryId(null)} title="Entry history" wide>
        <ErrorBanner error={history.error} />
        {history.isLoading ? (
          <p className="muted">Loading…</p>
        ) : (
          <Table<EntryRevision>
            rows={history.data ?? []}
            empty="No changes recorded for this entry."
            columns={[
              { header: "Changed", cell: (r) => fmtDateTime(r.at) },
              { header: "Reason", cell: (r) => r.reason },
              { header: "Before", cell: (r) => shiftSpan(r.before) },
              { header: "After", cell: (r) => shiftSpan(r.after) },
            ]}
          />
        )}
      </Drawer>
    </>
  );
}

/** Add a manual entry (`entry` undefined) or edit an entry's times and notes. A reason is always required. */
function EntryForm({
  entry,
  workers,
  roles,
  onClose,
}: {
  entry?: EntryView;
  workers: Worker[];
  roles: JobRole[];
  onClose: () => void;
}) {
  const qc = useQueryClient();
  const [workerId, setWorkerId] = useState(entry?.entry.worker_id ?? "");
  const [roleId, setRoleId] = useState(entry?.entry.role_id ?? "");
  const [clockIn, setClockIn] = useState(entry ? toLocalInput(entry.entry.clock_in) : "");
  const [clockOut, setClockOut] = useState(entry?.entry.clock_out ? toLocalInput(entry.entry.clock_out) : "");
  const [notes, setNotes] = useState(entry?.entry.notes ?? "");
  const [reason, setReason] = useState("");

  const save = useMutation({
    mutationFn: () => {
      if (entry) {
        const body: UpdateTimeEntryInput = {
          clock_in: fromLocalInput(clockIn),
          notes: notes.trim() || null,
          reason: reason.trim(),
          ...(clockOut ? { clock_out: fromLocalInput(clockOut) } : {}),
        };
        return patch<EntryView>(`/time-entries/${entry.entry.id}`, body);
      }
      const body: NewTimeEntry = {
        worker_id: workerId,
        role_id: roleId,
        clock_in: fromLocalInput(clockIn),
        clock_out: fromLocalInput(clockOut),
        notes: notes.trim() || null,
        reason: reason.trim(),
      };
      return post<EntryView>("/time-entries", body);
    },
    onSuccess: () => {
      qc.invalidateQueries({ queryKey: ["time-entries"] });
      qc.invalidateQueries({ queryKey: ["time-entry-history"] });
      onClose();
    },
  });

  const err = save.error;
  const worker = entry ? workers.find((w) => w.id === entry.entry.worker_id) : undefined;

  return (
    <form
      className="form"
      onSubmit={(e) => {
        e.preventDefault();
        save.mutate();
      }}
    >
      <ErrorBanner error={err && !(err instanceof ApiError && err.fields.length > 0) ? err : undefined} />
      {entry ? (
        <Field label="Worker">
          <input value={worker ? workerName(worker) : "—"} disabled />
        </Field>
      ) : (
        <>
          <Field label="Worker" error={fieldError(err, "worker_id")}>
            <select required value={workerId} onChange={(e) => setWorkerId(e.target.value)}>
              <option value="">Choose a worker</option>
              {workers.map((w) => (
                <option key={w.id} value={w.id}>{workerName(w)}</option>
              ))}
            </select>
          </Field>
          <Field label="Role" error={fieldError(err, "role_id")}>
            <select required value={roleId} onChange={(e) => setRoleId(e.target.value)}>
              <option value="">Choose a role</option>
              {roles.map((r) => (
                <option key={r.id} value={r.id}>{r.name}</option>
              ))}
            </select>
          </Field>
        </>
      )}
      <div className="row">
        <Field label="Clock in" error={fieldError(err, "clock_in")}>
          <input type="datetime-local" required value={clockIn} onChange={(e) => setClockIn(e.target.value)} />
        </Field>
        <Field label={entry ? "Clock out (leave blank to keep)" : "Clock out"} error={fieldError(err, "clock_out")}>
          <input type="datetime-local" required={!entry} value={clockOut} onChange={(e) => setClockOut(e.target.value)} />
        </Field>
      </div>
      <Field label="Notes" error={fieldError(err, "notes")}>
        <input value={notes} onChange={(e) => setNotes(e.target.value)} />
      </Field>
      <Field label="Reason (required)" error={fieldError(err, "reason")}>
        <input required value={reason} onChange={(e) => setReason(e.target.value)} />
      </Field>
      <div className="form-actions">
        <button type="submit" disabled={save.isPending}>{entry ? "Save changes" : "Add entry"}</button>
        <Button variant="secondary" onClick={onClose}>Cancel</Button>
      </div>
    </form>
  );
}
