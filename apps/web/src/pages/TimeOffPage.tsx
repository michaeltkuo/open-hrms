/** Time off (admin): the approval queue (approve or deny, with the balance after approval) and a month calendar of
 * pending and approved requests with holidays shaded. Built by WP-411. Settings live at /time-off/settings. */
import { useState } from "react";
import { Link } from "react-router-dom";
import { useMutation, useQueries, useQuery, useQueryClient } from "@tanstack/react-query";
import { get, post } from "../lib/api";
import type {
  ApproveTimeOffRequest,
  Holiday,
  Worker,
  TimeOffRequest,
  TypeBalance,
  WorkLocation,
} from "../lib/types";
import { ChevronLeft, ChevronRight, Settings } from "lucide-react";
import { Alert, Button, ErrorBanner, Field, FilterBar, PageHeader, StatusBadge, Table, Tabs } from "../components/ui";
import {
  canApproveTimeOff,
  canConfigureTimeOff,
  errorText,
  hours,
  isOwner,
  useCurrentUser,
  useTimeOffTypes,
} from "../components/TimeOffPanel";
import { workerName } from "./WorkersPage";

const STATUS_FILTERS: { value: string; label: string }[] = [
  { value: "pending", label: "Pending" },
  { value: "approved", label: "Approved" },
  { value: "denied", label: "Denied" },
  { value: "cancelled", label: "Cancelled" },
  { value: "all", label: "All" },
];

const WEEKDAYS = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

/** "YYYY-MM-DD" for a UTC calendar date. Month is 1-12. */
const isoDate = (y: number, m: number, d: number) =>
  `${y}-${String(m).padStart(2, "0")}-${String(d).padStart(2, "0")}`;

/** Weeks of the month grid. Null cells are outside the month. */
function monthGrid(year: number, month: number): (string | null)[] {
  const first = new Date(Date.UTC(year, month - 1, 1)).getUTCDay();
  const days = new Date(Date.UTC(year, month, 0)).getUTCDate();
  const cells: (string | null)[] = Array.from({ length: first }, () => null);
  for (let d = 1; d <= days; d++) cells.push(isoDate(year, month, d));
  while (cells.length % 7 !== 0) cells.push(null);
  return cells;
}

export function TimeOffPage() {
  const me = useCurrentUser();
  const canApprove = canApproveTimeOff(me.data);
  const [tab, setTab] = useState<"requests" | "calendar">("requests");

  return (
    <>
      <PageHeader
        title="Time off"
        description="Review requests and see who is out."
        action={
          canConfigureTimeOff(me.data) ? (
            <Link className="button" to="/time-off/settings">
              <Settings size={16} aria-hidden /> Time off settings
            </Link>
          ) : undefined
        }
      />
      <ErrorBanner error={me.error} />
      {me.data && !canApprove && (
        <Alert tone="warning">Your role cannot review time off requests. Ask an owner, HR admin or manager.</Alert>
      )}
      {canApprove && (
        <>
          <Tabs<"requests" | "calendar">
            label="Time off sections"
            value={tab}
            onChange={setTab}
            tabs={[
              { key: "requests", label: "Requests" },
              { key: "calendar", label: "Calendar" },
            ]}
          />
          {tab === "requests" ? <RequestsTab isOwner={isOwner(me.data)} /> : <CalendarTab />}
        </>
      )}
    </>
  );
}

function RequestsTab({ isOwner: owner }: { isOwner: boolean }) {
  const qc = useQueryClient();
  const [status, setStatus] = useState("pending");
  const [allowNegative, setAllowNegative] = useState(false);

  const params = status === "all" ? "" : `?status=${status}`;
  const requests = useQuery({
    queryKey: ["time-off-requests", status],
    queryFn: () => get<TimeOffRequest[]>(`/time-off/requests${params}`),
  });
  const workers = useQuery({ queryKey: ["workers"], queryFn: () => get<Worker[]>("/workers") });
  const types = useTimeOffTypes();

  const rows = requests.data ?? [];
  const workerIds = [...new Set(rows.filter((r) => r.status === "pending").map((r) => r.worker_id))];
  // Balances of every worker with a pending request, to show what each balance would be after approval.
  const balances = useQueries({
    queries: workerIds.map((id) => ({
      queryKey: ["time-off-balances", id],
      queryFn: () => get<TypeBalance[]>(`/workers/${id}/time-off/balances`),
    })),
  });
  const balanceFor = (workerId: string, typeId: string) => {
    const idx = workerIds.indexOf(workerId);
    const list = idx >= 0 ? balances[idx]?.data : undefined;
    return list?.find((b) => b.type.id === typeId);
  };

  const nameOf = (id: string) => {
    const w = workers.data?.find((x) => x.id === id);
    return w ? workerName(w) : "—";
  };
  const typeName = (id: string) => types.data?.find((t) => t.id === id)?.name ?? "—";

  const decide = useMutation({
    mutationFn: (req: { path: string; body: ApproveTimeOffRequest | { note: string } }) =>
      post<TimeOffRequest>(req.path, req.body),
    onSuccess: () => {
      qc.invalidateQueries({ queryKey: ["time-off-requests"] });
      qc.invalidateQueries({ queryKey: ["time-off-balances"] });
      qc.invalidateQueries({ queryKey: ["time-off-calendar"] });
    },
  });

  const approve = (r: TimeOffRequest) => {
    const body: ApproveTimeOffRequest = owner && allowNegative ? { allow_negative: true } : {};
    decide.mutate({ path: `/time-off/requests/${r.id}/approve`, body });
  };

  const deny = (r: TimeOffRequest) => {
    const note = window.prompt("Why is this request being denied?");
    if (!note || note.trim() === "") return;
    decide.mutate({ path: `/time-off/requests/${r.id}/deny`, body: { note: note.trim() } });
  };

  return (
    <>
      <FilterBar>
        <Field label="Status">
          <select value={status} onChange={(e) => setStatus(e.target.value)}>
            {STATUS_FILTERS.map((s) => <option key={s.value} value={s.value}>{s.label}</option>)}
          </select>
        </Field>
        {owner && (
          <label className="field check grow">
            <input type="checkbox" checked={allowNegative} onChange={(e) => setAllowNegative(e.target.checked)} />
            <span>Owner override: approve even when the balance is short</span>
          </label>
        )}
      </FilterBar>
      <ErrorBanner error={requests.error ?? decide.error ?? workers.error} />
      {decide.isError && <p className="muted small">{errorText(decide.error)}</p>}
      <Table
        rows={rows}
        empty="No time off requests match this filter."
        columns={[
          { header: "Worker", cell: (r: TimeOffRequest) => <Link to={`/workers/${r.worker_id}`}>{nameOf(r.worker_id)}</Link> },
          { header: "Type", cell: (r: TimeOffRequest) => typeName(r.type_id) },
          { header: "Dates", cell: (r: TimeOffRequest) => (r.start_date === r.end_date ? r.start_date : `${r.start_date} to ${r.end_date}`) },
          { header: "Hours", align: "right", cell: (r: TimeOffRequest) => hours(r.total_minutes) },
          {
            header: "Balance after",
            align: "right",
            cell: (r: TimeOffRequest) => {
              if (r.status !== "pending") return "—";
              const b = balanceFor(r.worker_id, r.type_id);
              return b ? hours(b.balance_minutes - r.total_minutes) : "—";
            },
          },
          {
            header: "Status",
            cell: (r: TimeOffRequest) => (
              <>
                <StatusBadge status={r.status} />
                {r.decision_note && <small className="muted"><br />{r.decision_note}</small>}
              </>
            ),
          },
          {
            header: "",
            cell: (r: TimeOffRequest) =>
              r.status === "pending" ? (
                <div className="row-actions">
                  <button className="link" disabled={decide.isPending} onClick={() => approve(r)}>Approve</button>
                  <button className="link danger" disabled={decide.isPending} onClick={() => deny(r)}>Deny</button>
                </div>
              ) : null,
          },
        ]}
      />
    </>
  );
}

function CalendarTab() {
  const today = new Date();
  const [year, setYear] = useState(today.getUTCFullYear());
  const [month, setMonth] = useState(today.getUTCMonth() + 1);
  const [locationId, setLocationId] = useState("");

  const from = isoDate(year, month, 1);
  const to = isoDate(year, month, new Date(Date.UTC(year, month, 0)).getUTCDate());
  const loc = locationId ? `&location_id=${locationId}` : "";

  const calendar = useQuery({
    queryKey: ["time-off-calendar", from, to, locationId],
    queryFn: () => get<TimeOffRequest[]>(`/time-off/calendar?from=${from}&to=${to}${loc}`),
  });
  const holidays = useQuery({
    queryKey: ["holidays", year],
    queryFn: () => get<Holiday[]>(`/holidays?year=${year}`),
  });
  const locations = useQuery({ queryKey: ["work-locations"], queryFn: () => get<WorkLocation[]>("/work-locations") });
  const workers = useQuery({ queryKey: ["workers"], queryFn: () => get<Worker[]>("/workers") });
  const types = useTimeOffTypes();

  const holidayByDate = new Map<string, Holiday>();
  for (const h of holidays.data ?? []) {
    if (h.date >= from && h.date <= to) holidayByDate.set(h.date, h);
  }

  // Each request appears on the dates it charges (holidays are already skipped by the API).
  const entriesByDate = new Map<string, { request: TimeOffRequest; label: string }[]>();
  for (const r of calendar.data ?? []) {
    const worker = workers.data?.find((w) => w.id === r.worker_id);
    const type = types.data?.find((t) => t.id === r.type_id);
    const label = `${worker ? workerName(worker) : "—"} (${type?.name ?? "—"})`;
    for (const d of r.days) {
      if (d.date < from || d.date > to) continue;
      const list = entriesByDate.get(d.date) ?? [];
      list.push({ request: r, label });
      entriesByDate.set(d.date, list);
    }
  }

  const shiftMonth = (delta: number) => {
    const d = new Date(Date.UTC(year, month - 1 + delta, 1));
    setYear(d.getUTCFullYear());
    setMonth(d.getUTCMonth() + 1);
  };

  const monthLabel = new Date(Date.UTC(year, month - 1, 1)).toLocaleDateString(undefined, {
    month: "long",
    year: "numeric",
    timeZone: "UTC",
  });
  const cells = monthGrid(year, month);

  return (
    <>
      <div className="toolbar calendar-toolbar">
        <Button variant="secondary" size="sm" icon={ChevronLeft} aria-label="Previous month" onClick={() => shiftMonth(-1)} />
        <strong>{monthLabel}</strong>
        <Button variant="secondary" size="sm" icon={ChevronRight} aria-label="Next month" onClick={() => shiftMonth(1)} />
        <Field label="Work location">
          <select value={locationId} onChange={(e) => setLocationId(e.target.value)}>
            <option value="">All locations</option>
            {locations.data?.map((l) => <option key={l.id} value={l.id}>{l.name}</option>)}
          </select>
        </Field>
      </div>
      <ErrorBanner error={calendar.error ?? holidays.error} />
      <div className="calendar">
        {WEEKDAYS.map((w) => <div key={w} className="calendar-head">{w}</div>)}
        {cells.map((date, i) => {
          if (!date) return <div key={`blank-${i}`} className="calendar-cell blank" />;
          const holiday = holidayByDate.get(date);
          const entries = entriesByDate.get(date) ?? [];
          return (
            <div key={date} className={`calendar-cell${holiday ? " holiday" : ""}`}>
              <div className="calendar-date">{Number(date.slice(8))}</div>
              {holiday && <small className="calendar-note">{holiday.name}</small>}
              {entries.map((e) => (
                <small key={`${e.request.id}-${date}`} className={`calendar-entry ${e.request.status}`}>
                  {e.label}
                </small>
              ))}
            </div>
          );
        })}
      </div>
      <p className="subtle small mt-2">Dashed entries are pending. Shaded days are holidays.</p>
    </>
  );
}
