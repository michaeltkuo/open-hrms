/** My work logs (WP-313, contractors): my logged work and a form to add one. */
import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { get, post } from "../lib/api";
import type { Minutes, NewWorkLog, SessionUser, WorkLog } from "../lib/types";
import { ErrorBanner, Field, PageHeader, Table } from "../components/ui";

const DESCRIPTION_MAX = 2000;

const localDate = (d: Date) =>
  `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
const hours = (m: Minutes | null) => (m === null ? "" : (m / 60).toFixed(2));
const money = (cents: number | null) =>
  cents === null ? "" : (cents / 100).toLocaleString("en-US", { style: "currency", currency: "USD" });
const fmtDate = (iso: string) => new Date(`${iso}T00:00:00`).toLocaleDateString([], { month: "short", day: "numeric", year: "numeric" });
const words = (s: string) => s.replace(/_/g, " ");

type Measure = "hours" | "quantity";

export function MyWorkLogsPage() {
  const qc = useQueryClient();
  const me = useQuery({ queryKey: ["me"], queryFn: () => get<SessionUser>("/me") });
  const logs = useQuery({ queryKey: ["me-work-logs"], queryFn: () => get<WorkLog[]>("/me/work-logs") });

  const today = localDate(new Date());
  const [workDate, setWorkDate] = useState(today);
  const [description, setDescription] = useState("");
  const [measure, setMeasure] = useState<Measure>("hours");
  const [value, setValue] = useState("");
  const [eventId, setEventId] = useState("");

  const add = useMutation({
    mutationFn: (body: NewWorkLog) => post<WorkLog>("/work-logs", body),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: ["me-work-logs"] });
      setDescription("");
      setValue("");
      setEventId("");
    },
  });

  const workerId = me.data?.worker_id ?? null;
  const amount = Number(value);
  const valueValid = value !== "" && Number.isFinite(amount) && amount > 0;
  const minutes = Math.round(amount * 60);
  const formValid =
    workerId !== null &&
    description.trim().length > 0 &&
    description.trim().length <= DESCRIPTION_MAX &&
    workDate <= today &&
    valueValid &&
    (measure === "quantity" || minutes > 0);

  return (
    <div className="worker-portal">
      <PageHeader title="My work logs" />
      <ErrorBanner error={add.error ?? me.error ?? logs.error} />

      <section className="card">
        <h2>Add work</h2>
        {me.isSuccess && workerId === null ? (
          <p className="muted">Your account is not linked to a worker record, so you cannot log work.</p>
        ) : (
          <form
            className="form"
            onSubmit={(e) => {
              e.preventDefault();
              if (!formValid || workerId === null) return;
              const body: NewWorkLog = {
                worker_id: workerId,
                work_date: workDate,
                role_id: null,
                shift_id: null,
                event_id: eventId.trim() === "" ? null : eventId.trim(),
                description: description.trim(),
                quantity: measure === "quantity" ? Math.round(amount) : null,
                minutes: measure === "hours" ? minutes : null,
                amount: null,
              };
              add.mutate(body);
            }}
          >
            <div className="row">
              <Field label="Date">
                <input type="date" value={workDate} max={today} onChange={(e) => setWorkDate(e.target.value)} />
              </Field>
              <Field label="Measured in">
                <select value={measure} onChange={(e) => setMeasure(e.target.value as Measure)}>
                  <option value="hours">Hours</option>
                  <option value="quantity">Quantity (units)</option>
                </select>
              </Field>
              <Field label={measure === "hours" ? "Hours" : "Units"}>
                <input
                  type="number"
                  inputMode="decimal"
                  min={measure === "hours" ? 0.01 : 1}
                  step={measure === "hours" ? 0.25 : 1}
                  value={value}
                  onChange={(e) => setValue(e.target.value)}
                />
              </Field>
            </div>
            <Field label="What did you do?">
              <textarea
                rows={3}
                maxLength={DESCRIPTION_MAX}
                value={description}
                onChange={(e) => setDescription(e.target.value)}
              />
            </Field>
            <Field label="Event ID (optional)">
              <input value={eventId} onChange={(e) => setEventId(e.target.value)} />
            </Field>
            <button type="submit" disabled={add.isPending || !formValid}>
              Submit work log
            </button>
          </form>
        )}
      </section>

      <section className="card">
        <h2>My logs</h2>
        {logs.isPending ? (
          <p className="muted">Loading…</p>
        ) : (
          <Table
            rows={logs.data ?? []}
            empty="No work logged yet."
            columns={[
              { header: "Date", cell: (l: WorkLog) => fmtDate(l.work_date) },
              { header: "Description", cell: (l: WorkLog) => l.description },
              {
                header: "Hours / units",
                cell: (l: WorkLog) => (l.minutes !== null ? `${hours(l.minutes)} h` : l.quantity !== null ? `${l.quantity} units` : ""),
              },
              { header: "Amount", cell: (l: WorkLog) => money(l.amount) },
              {
                header: "Status",
                cell: (l: WorkLog) => (
                  <>
                    {words(l.status)}
                    {l.decision_note && <small className="muted"><br />{l.decision_note}</small>}
                  </>
                ),
              },
            ]}
          />
        )}
      </section>
    </div>
  );
}
