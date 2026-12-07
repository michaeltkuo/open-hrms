/** Shift board, manager view (WP-311, WP-315). Tabs for pending shift requests, accepted swaps waiting for
 * approval, and open shift drops. Approve and decline buttons are shown only to roles that may change schedules. */
import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, get } from "../lib/api";
import type {
  AccountUser,
  JobRole,
  ShiftDrop,
  ShiftRequest,
  ShiftSwap,
  ShiftView,
  Uuid,
  Worker,
  WorkLocation,
} from "../lib/types";
import { ErrorBanner, PageHeader, Table } from "../components/ui";
import { canReadSchedule, canWriteSchedule, errorMessage, rangeInZone } from "../components/ShiftForm";
import { workerName } from "./WorkersPage";

type Tab = "requests" | "swaps" | "drops";

const TABS: { value: Tab; label: string }[] = [
  { value: "requests", label: "Requests" },
  { value: "swaps", label: "Swaps" },
  { value: "drops", label: "Open drops" },
];

export function ShiftBoardAdminPage() {
  const qc = useQueryClient();
  const [tab, setTab] = useState<Tab>("requests");

  const me = useQuery({ queryKey: ["me"], queryFn: () => get<AccountUser>("/me") });
  const canRead = canReadSchedule(me.data);
  const canWrite = canWriteSchedule(me.data);

  const requests = useQuery({
    queryKey: ["shift-requests", "pending"],
    queryFn: () => get<ShiftRequest[]>("/shift-requests?status=pending"),
    enabled: canRead,
  });
  const swaps = useQuery({
    queryKey: ["shift-swaps", "accepted"],
    queryFn: () => get<ShiftSwap[]>("/shift-swaps?status=accepted"),
    enabled: canRead,
  });
  const drops = useQuery({
    queryKey: ["shift-drops", "open"],
    queryFn: () => get<ShiftDrop[]>("/shift-drops?status=open"),
    enabled: canRead,
  });
  const shifts = useQuery({ queryKey: ["shifts", "all"], queryFn: () => get<ShiftView[]>("/shifts"), enabled: canRead });
  const workers = useQuery({ queryKey: ["workers"], queryFn: () => get<Worker[]>("/workers"), enabled: canRead });
  const locations = useQuery({
    queryKey: ["work-locations"],
    queryFn: () => get<WorkLocation[]>("/work-locations"),
    enabled: canRead,
  });
  const roles = useQuery({ queryKey: ["job-roles"], queryFn: () => get<JobRole[]>("/job-roles"), enabled: canRead });

  const decide = useMutation({
    mutationFn: (req: { path: string }) => api<unknown>("POST", req.path),
    onSuccess: () => {
      qc.invalidateQueries({ queryKey: ["shift-requests"] });
      qc.invalidateQueries({ queryKey: ["shift-swaps"] });
      qc.invalidateQueries({ queryKey: ["shifts"] });
      qc.invalidateQueries({ queryKey: ["event-shifts"] });
    },
  });

  const shiftById = (id: Uuid) => shifts.data?.find((s) => s.id === id);
  const workerOf = (id: Uuid) => {
    const w = workers.data?.find((x) => x.id === id);
    return w ? workerName(w) : "Worker";
  };
  const describeShift = (id: Uuid) => {
    const s = shiftById(id);
    if (!s) return "Shift no longer listed";
    const tz = locations.data?.find((l) => l.id === s.location_id)?.time_zone ?? "UTC";
    const role = roles.data?.find((r) => r.id === s.role_id)?.name ?? "Role";
    const place = locations.data?.find((l) => l.id === s.location_id)?.name ?? "";
    return (
      <>
        {role}
        <br />
        <small className="muted">
          {rangeInZone(s.starts_at, s.ends_at, tz)}
          {place ? ` · ${place}` : ""}
        </small>
      </>
    );
  };

  /** Plain-text time range of a shift for the swap table. */
  const describeShiftPlain = (id: Uuid): string => {
    const s = shiftById(id);
    if (!s) return "Shift no longer listed";
    const tz = locations.data?.find((l) => l.id === s.location_id)?.time_zone ?? "UTC";
    return rangeInZone(s.starts_at, s.ends_at, tz);
  };

  const actions = (path: string, labels: [string, string]) =>
    canWrite && (
      <>
        <button className="link" onClick={() => decide.mutate({ path: `${path}/approve` })} disabled={decide.isPending}>
          {labels[0]}
        </button>
        {labels[1] && (
          <>
            {" "}
            <button className="link" onClick={() => decide.mutate({ path: `${path}/decline` })} disabled={decide.isPending}>
              {labels[1]}
            </button>
          </>
        )}
      </>
    );

  const error = me.error ?? requests.error ?? swaps.error ?? drops.error ?? shifts.error ?? workers.error ?? decide.error;

  return (
    <>
      <PageHeader title="Shift board" />
      <ErrorBanner error={error ? errorMessage(error) : null} />
      {me.data && !canRead && <p className="muted">Your role cannot view shift requests or swaps.</p>}

      <nav className="tabs" aria-label="Shift board sections">
        {TABS.map((t) => (
          <button
            key={t.value}
            className={tab === t.value ? "tab active" : "tab"}
            aria-pressed={tab === t.value}
            onClick={() => setTab(t.value)}
          >
            {t.label}
            {t.value === "requests" && requests.data ? ` (${requests.data.length})` : ""}
            {t.value === "swaps" && swaps.data ? ` (${swaps.data.length})` : ""}
            {t.value === "drops" && drops.data ? ` (${drops.data.length})` : ""}
          </button>
        ))}
      </nav>

      {tab === "requests" && (
        <Table<ShiftRequest>
          rows={requests.data ?? []}
          empty="No pending requests."
          columns={[
            { header: "Shift", cell: (r) => describeShift(r.shift_id) },
            { header: "Worker", cell: (r) => workerOf(r.worker_id) },
            { header: "Requested", cell: (r) => new Date(r.created_at).toLocaleDateString() },
            { header: "", cell: (r) => actions(`/shift-requests/${r.id}`, ["Approve", "Decline"]) },
          ]}
        />
      )}

      {tab === "swaps" && (
        <Table<ShiftSwap>
          rows={swaps.data ?? []}
          empty="No swaps waiting for approval."
          columns={[
            {
              header: "Gives up",
              cell: (s) => (
                <>
                  {workerOf(s.requester_worker_id)}
                  <br />
                  <small className="muted">{describeShiftPlain(s.requester_shift_id)}</small>
                </>
              ),
            },
            {
              header: "Takes",
              cell: (s) => (
                <>
                  {workerOf(s.target_worker_id)}
                  <br />
                  <small className="muted">{describeShiftPlain(s.target_shift_id)}</small>
                </>
              ),
            },
            { header: "Status", cell: (s) => s.status },
            { header: "", cell: (s) => actions(`/shift-swaps/${s.id}`, ["Approve", ""]) },
          ]}
        />
      )}

      {tab === "drops" && (
        <Table<ShiftDrop>
          rows={drops.data ?? []}
          empty="No open drops."
          columns={[
            {
              header: "Date",
              cell: (d) => {
                const s = shiftById(d.shift_id);
                if (!s) return "Shift no longer listed";
                const tz = locations.data?.find((l) => l.id === s.location_id)?.time_zone ?? "UTC";
                return new Intl.DateTimeFormat("en-US", { timeZone: tz, weekday: "short", month: "short", day: "numeric" }).format(
                  new Date(s.starts_at),
                );
              },
            },
            {
              header: "Time",
              cell: (d) => {
                const s = shiftById(d.shift_id);
                if (!s) return "";
                const tz = locations.data?.find((l) => l.id === s.location_id)?.time_zone ?? "UTC";
                return rangeInZone(s.starts_at, s.ends_at, tz);
              },
            },
            {
              header: "Role",
              cell: (d) => {
                const s = shiftById(d.shift_id);
                return s ? (roles.data?.find((r) => r.id === s.role_id)?.name ?? "Role") : "";
              },
            },
            {
              header: "Location",
              cell: (d) => {
                const s = shiftById(d.shift_id);
                return s ? (locations.data?.find((l) => l.id === s.location_id)?.name ?? "") : "";
              },
            },
            { header: "Dropped by", cell: (d) => workerOf(d.worker_id) },
          ]}
        />
      )}
    </>
  );
}
