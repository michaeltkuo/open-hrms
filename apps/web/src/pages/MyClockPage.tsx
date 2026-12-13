/** Clock (WP-313, WP-315): clock in and out, breaks, a ticking timer and today's entries for the signed-in worker. */
import { useEffect, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ApiError, get, post } from "../lib/api";
import type { EntryView, JobRoleRef, MyShift, SessionUser, TimeEntry, Uuid } from "../lib/types";
import { Coffee, LogIn, LogOut, Play, UserX } from "lucide-react";
import {
  Alert,
  Button,
  EmptyState,
  ErrorBanner,
  Field,
  PageHeader,
  Section,
  StatusBadge,
  Table,
} from "../components/ui";

const localDate = (d: Date) =>
  `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
const fmtTime = (iso: string) => new Date(iso).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });
const hours = (minutes: number | null) => (minutes === null ? "Open" : (minutes / 60).toFixed(2));

/** H:MM:SS for a duration in milliseconds. */
function clockText(ms: number): string {
  const total = Math.max(0, Math.floor(ms / 1000));
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  return `${h}:${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`;
}

export function MyClockPage() {
  const qc = useQueryClient();
  const today = localDate(new Date());
  const tomorrow = localDate(new Date(Date.now() + 24 * 60 * 60 * 1000));

  const me = useQuery({ queryKey: ["me"], queryFn: () => get<SessionUser>("/me") });
  const workerId = me.data?.worker_id ?? null;
  const clock = useQuery({ queryKey: ["me-clock"], queryFn: () => get<TimeEntry | null>("/me/clock") });
  const todays = useQuery({
    queryKey: ["time-entries-today", workerId, today],
    queryFn: () => get<EntryView[]>(`/time-entries?worker_id=${workerId}&from=${today}&to=${today}`),
    enabled: workerId !== null,
  });
  const shifts = useQuery({
    queryKey: ["me-shifts-clock", today],
    queryFn: () => get<MyShift[]>(`/me/shifts?from=${today}&to=${tomorrow}`),
  });
  // Workers cannot read /job-roles; /me/roles lists the roles they may clock in under.
  // A 403 means the account is not linked to a worker, so the clock is hidden.
  const roles = useQuery({ queryKey: ["me-roles"], queryFn: () => get<JobRoleRef[]>("/me/roles") });
  const notLinked = roles.error instanceof ApiError && roles.error.status === 403;

  const [shiftId, setShiftId] = useState("");
  const [roleChoice, setRoleChoice] = useState("");
  const [now, setNow] = useState(() => Date.now());

  const entry = clock.data ?? null;
  const running = entry !== null && entry.clock_out === null;
  const openBreak = running ? (entry.breaks.find((b) => b.end === null) ?? null) : null;

  useEffect(() => {
    if (!running) return;
    const t = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(t);
  }, [running]);

  const act = useMutation({
    mutationFn: ({ path, body }: { path: string; body?: unknown }) => post<unknown>(path, body ?? {}),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: ["me-clock"] });
      void qc.invalidateQueries({ queryKey: ["time-entries-today"] });
    },
  });

  const pickedShift: MyShift | null = shiftId ? (shifts.data?.find((s) => s.id === shiftId) ?? null) : null;
  const roleId: Uuid = pickedShift ? pickedShift.role_id : roleChoice;
  const canClockIn = !running && roleId !== "" && workerId !== null;

  const clockIn = () => {
    act.mutate(
      { path: "/me/clock/in", body: { role_id: roleId, shift_id: shiftId || null } },
      {
        onSuccess: () => {
          setShiftId("");
          setRoleChoice("");
        },
      },
    );
  };

  const elapsed = running ? now - Date.parse(entry.clock_in) : 0;
  const breakElapsed = openBreak ? now - Date.parse(openBreak.start) : 0;

  if (notLinked) {
    return (
      <div className="worker-portal">
        <PageHeader title="Clock" back={{ to: "/me", label: "My home" }} />
        <EmptyState icon={UserX} title="Your account is not linked to a worker." />
      </div>
    );
  }

  return (
    <div className="worker-portal">
      <PageHeader title="Clock" back={{ to: "/me", label: "My home" }} />
      <ErrorBanner error={act.error ?? clock.error ?? todays.error ?? roles.error} />

      <section className="card clock-panel">
        {clock.isPending ? (
          <p className="muted">Loading…</p>
        ) : running ? (
          <>
            <p className="clock-time" aria-live="polite">
              {clockText(elapsed)}
            </p>
            <p className="muted">
              Clocked in at {fmtTime(entry.clock_in)}
              {openBreak ? ` · on break for ${clockText(breakElapsed)}` : ""}
            </p>
            {openBreak ? (
              <Button
                className="big"
                icon={Play}
                disabled={act.isPending}
                onClick={() => act.mutate({ path: "/me/clock/break/end" })}
              >
                End break
              </Button>
            ) : (
              <Button
                className="big"
                variant="secondary"
                icon={Coffee}
                disabled={act.isPending}
                onClick={() => act.mutate({ path: "/me/clock/break/start", body: { paid: false } })}
              >
                Start break
              </Button>
            )}
            <Button
              className="big"
              variant="danger"
              icon={LogOut}
              disabled={act.isPending || openBreak !== null}
              onClick={() => act.mutate({ path: "/me/clock/out" })}
            >
              Clock out
            </Button>
            {openBreak !== null && <Alert tone="info">End your break before you clock out.</Alert>}
          </>
        ) : (
          <>
            <p className="clock-time">Not clocked in</p>
            <div className="form">
              <Field label="Shift (optional)">
                <select value={shiftId} onChange={(e) => setShiftId(e.target.value)}>
                  <option value="">No shift</option>
                  {(shifts.data ?? []).map((s) => (
                    <option key={s.id} value={s.id}>
                      {fmtTime(s.starts_at)} to {fmtTime(s.ends_at)} · {s.role_name} · {s.location_name}
                    </option>
                  ))}
                </select>
              </Field>
              {!pickedShift && (roles.data?.length ?? 0) > 0 && (
                <Field label="Role">
                  <select value={roleChoice} onChange={(e) => setRoleChoice(e.target.value)}>
                    <option value="">Choose a role</option>
                    {(roles.data ?? []).map((r) => (
                      <option key={r.id} value={r.id}>
                        {r.name}
                      </option>
                    ))}
                  </select>
                </Field>
              )}
              {!pickedShift && !roleChoice && <p className="subtle small">Pick a shift or a role to clock in.</p>}
            </div>
            <Button className="big" icon={LogIn} disabled={act.isPending || !canClockIn} onClick={clockIn}>
              Clock in
            </Button>
          </>
        )}
      </section>

      <Section title="Today">
        <Table
          rows={todays.data ?? []}
          empty="No time recorded today."
          columns={[
            { header: "In", cell: (v: EntryView) => fmtTime(v.entry.clock_in) },
            { header: "Out", cell: (v: EntryView) => (v.entry.clock_out ? fmtTime(v.entry.clock_out) : "Open") },
            { header: "Breaks", align: "right", cell: (v: EntryView) => String(v.entry.breaks.length) },
            {
              header: "Hours",
              align: "right",
              cell: (v: EntryView) => (v.entry.voided ? <StatusBadge status="voided" /> : hours(v.worked_minutes)),
            },
            {
              header: "Flags",
              cell: (v: EntryView) =>
                v.exceptions.length > 0 ? (
                  <div className="inline">
                    {v.exceptions.map((x) => (
                      <StatusBadge key={x} status={x} />
                    ))}
                  </div>
                ) : (
                  ""
                ),
            },
          ]}
        />
      </Section>
    </div>
  );
}
