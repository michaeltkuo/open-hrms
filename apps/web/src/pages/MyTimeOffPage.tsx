/** My time off: balances by type, a request form that shows the balance after, and my requests with cancel (WP-413). */
import { useState, type FormEvent } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { get, post, ApiError } from "../lib/api";
import type {
  CreatedTimeOffRequest,
  DayPart,
  NewMyTimeOffRequest,
  TimeOffRequest,
  TimeOffType,
  TypeBalance,
} from "../lib/types";
import { CalendarClock, Send } from "lucide-react";
import {
  Alert,
  Button,
  EmptyState,
  ErrorBanner,
  Field,
  PageHeader,
  Section,
  StatCard,
  StatusBadge,
  Table,
} from "../components/ui";
import { hours } from "../components/TimeOffPanel";

/** Most days one request may cover (server limit, crates/core/src/time_off_requests.rs MAX_DAYS). */
const MAX_DAYS = 60;
/** Longest note (server limit, MAX_NOTE_LEN). */
const MAX_NOTE = 500;
/** Most minutes one day may carry (a full day). */
const MAX_DAY_MINUTES = 1440;

const fmtDate = (iso: string) =>
  new Date(`${iso}T00:00:00`).toLocaleDateString("en-US", { year: "numeric", month: "short", day: "numeric" });

/** Result of turning a date range and hours per day into request days. Weekends are not charged. */
interface Plan {
  days: DayPart[];
  error: string | null;
}

/** Builds one DayPart per weekday from `start` to `end` inclusive. Pure: no network access. */
function planDays(start: string, end: string, perDayHours: string): Plan {
  if (!start || !end) return { days: [], error: null };
  if (end < start) return { days: [], error: "The end date is before the start date." };
  const perDay = Number(perDayHours);
  const minutes = Math.round(perDay * 60);
  if (!Number.isFinite(perDay) || perDay <= 0 || minutes < 1 || minutes > MAX_DAY_MINUTES) {
    return { days: [], error: "Hours per day must be more than 0 and at most 24." };
  }
  const days: DayPart[] = [];
  const cur = new Date(`${start}T00:00:00Z`);
  const last = new Date(`${end}T00:00:00Z`);
  for (; cur <= last; cur.setUTCDate(cur.getUTCDate() + 1)) {
    const dow = cur.getUTCDay();
    if (dow === 0 || dow === 6) continue;
    days.push({ date: cur.toISOString().slice(0, 10), minutes });
    if (days.length > MAX_DAYS) return { days: [], error: `A request covers at most ${MAX_DAYS} weekdays.` };
  }
  if (days.length === 0) return { days, error: "The range has no weekdays." };
  return { days, error: null };
}

export function MyTimeOffPage() {
  const types = useQuery({ queryKey: ["time-off-types"], queryFn: () => get<TimeOffType[]>("/time-off/types") });
  const balances = useQuery({
    queryKey: ["my-time-off-balances"],
    queryFn: () => get<TypeBalance[]>("/me/time-off/balances"),
  });
  const requests = useQuery({
    queryKey: ["my-time-off-requests"],
    queryFn: () => get<TimeOffRequest[]>("/me/time-off/requests"),
  });

  const typeName = (id: string) => types.data?.find((t) => t.id === id)?.name ?? "Unknown type";
  const balanceRows = balances.data ?? [];
  const requestRows = requests.data ?? [];

  return (
    <div className="worker-portal">
      <PageHeader title="My time off" back={{ to: "/me", label: "My home" }} />
      <ErrorBanner error={types.error ?? balances.error ?? requests.error} />

      {balances.isPending && <p className="muted">Loading balances…</p>}
      {balances.data &&
        (balanceRows.length === 0 ? (
          <EmptyState compact icon={CalendarClock}>
            No time-off types are set up yet.
          </EmptyState>
        ) : (
          <div className="stats" aria-label="Balances">
            {balanceRows.map((b) => (
              <StatCard
                key={b.type.id}
                label={b.type.name}
                value={b.type.tracks_balance ? `${hours(b.balance_minutes)} h` : "Not tracked"}
                hint={b.type.paid ? "Paid" : "Unpaid"}
              />
            ))}
          </div>
        ))}

      <RequestForm types={types.data ?? []} balances={balanceRows} />

      <Section title="My requests" className="mt-6">
        {requests.isPending && <p className="muted">Loading requests…</p>}
        {requests.data && (
          <Table
            rows={requestRows}
            empty="You have no time-off requests yet."
            columns={[
              {
                header: "Dates",
                cell: (r) =>
                  r.start_date === r.end_date
                    ? fmtDate(r.start_date)
                    : `${fmtDate(r.start_date)} – ${fmtDate(r.end_date)}`,
              },
              { header: "Type", cell: (r) => typeName(r.type_id) },
              { header: "Hours", align: "right", cell: (r) => `${hours(r.total_minutes)} h` },
              { header: "Status", cell: (r) => <StatusBadge status={r.status} /> },
              { header: "Note", cell: (r) => r.decision_note ?? r.note ?? "" },
              { header: "", key: "actions", cell: (r) => <CancelButton request={r} /> },
            ]}
          />
        )}
      </Section>
    </div>
  );
}

/** Request form: type, dates, hours per day and a note. Shows the balance after the request (WP-413). */
function RequestForm({ types, balances }: { types: TimeOffType[]; balances: TypeBalance[] }) {
  const qc = useQueryClient();
  const active = types.filter((t) => t.active);
  const [typeChoice, setTypeChoice] = useState("");
  const [start, setStart] = useState("");
  const [end, setEnd] = useState("");
  const [perDay, setPerDay] = useState("8");
  const [note, setNote] = useState("");
  const typeId = active.some((t) => t.id === typeChoice) ? typeChoice : (active[0]?.id ?? "");

  const plan = planDays(start, end, perDay);
  const total = plan.days.reduce((sum, d) => sum + d.minutes, 0);
  const balance = balances.find((b) => b.type.id === typeId);
  const after = balance && balance.type.tracks_balance ? balance.balance_minutes - total : null;
  const tooLong = note.length > MAX_NOTE;

  const create = useMutation({
    mutationFn: (body: NewMyTimeOffRequest) => post<CreatedTimeOffRequest>("/me/time-off/requests", body),
    onSuccess: () => {
      setStart("");
      setEnd("");
      setNote("");
      qc.invalidateQueries({ queryKey: ["my-time-off-requests"] });
      qc.invalidateQueries({ queryKey: ["my-time-off-balances"] });
    },
  });

  function submit(e: FormEvent) {
    e.preventDefault();
    if (!typeId || plan.error || plan.days.length === 0 || tooLong) return;
    create.mutate({ type_id: typeId, days: plan.days, note: note.trim() === "" ? null : note.trim() });
  }

  const skipped = create.data?.skipped_holidays ?? [];
  const apiError = create.error instanceof ApiError ? create.error.field("days") : undefined;

  return (
    <Section title="Request time off">
      <form className="form" onSubmit={submit}>
        <ErrorBanner error={create.error} />
        {create.isSuccess && (
          <Alert tone="success">
            Request submitted.
            {skipped.length > 0 && ` ${skipped.length} holiday${skipped.length === 1 ? "" : "s"} not charged.`}
          </Alert>
        )}
        <Field label="Type">
          <select value={typeId} onChange={(e) => setTypeChoice(e.target.value)} required>
            {active.map((t) => (
              <option key={t.id} value={t.id}>
                {t.name}
              </option>
            ))}
          </select>
        </Field>
        <div className="row">
          <Field label="First day">
            <input type="date" value={start} onChange={(e) => setStart(e.target.value)} required />
          </Field>
          <Field label="Last day">
            <input type="date" value={end} onChange={(e) => setEnd(e.target.value)} required />
          </Field>
        </div>
        <Field label="Hours per day">
          <input
            type="number"
            min={0.25}
            max={24}
            step={0.25}
            value={perDay}
            onChange={(e) => setPerDay(e.target.value)}
            required
          />
        </Field>
        <Field label="Note (optional)" error={tooLong ? `Keep the note to ${MAX_NOTE} characters.` : undefined}>
          <textarea value={note} onChange={(e) => setNote(e.target.value)} rows={2} />
        </Field>
        {plan.error && <small className="error">{plan.error}</small>}
        {apiError && <small className="error">{apiError}</small>}
        {plan.days.length > 0 && (
          <Alert
            tone="info"
            title={`${plan.days.length} weekday${plan.days.length === 1 ? "" : "s"} · ${hours(total)} h requested`}
          >
            Weekends are not charged; holidays are skipped when the request is saved.
            {after !== null && ` Balance after this request: ${hours(after)} h.`}
          </Alert>
        )}
        <div className="form-actions">
          <Button
            type="submit"
            icon={Send}
            disabled={create.isPending || !typeId || plan.days.length === 0 || plan.error !== null || tooLong}
          >
            {create.isPending ? "Submitting…" : "Submit request"}
          </Button>
        </div>
      </form>
    </Section>
  );
}

/** Cancel for a request the worker may still withdraw: only pending ones (approved ones need an approver). */
function CancelButton({ request }: { request: TimeOffRequest }) {
  const qc = useQueryClient();
  const cancel = useMutation({
    mutationFn: () => post<TimeOffRequest>(`/time-off/requests/${request.id}/cancel`, undefined),
    onSuccess: () => {
      qc.invalidateQueries({ queryKey: ["my-time-off-requests"] });
      qc.invalidateQueries({ queryKey: ["my-time-off-balances"] });
    },
  });
  if (request.status !== "pending") return null;
  return (
    <div className="row-actions">
      <Button variant="danger" size="sm" disabled={cancel.isPending} onClick={() => cancel.mutate()}>
        {cancel.isPending ? "Cancelling…" : "Cancel"}
      </Button>
      <ErrorBanner error={cancel.error} />
    </div>
  );
}
