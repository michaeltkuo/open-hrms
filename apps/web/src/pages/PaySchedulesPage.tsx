/** Pay schedules (WP-312): list, create and edit schedules, then generate and review the periods of one schedule.
 * Frequency and anchor date are fixed once a schedule exists (the API does not change them), so edit covers the
 * name, the pay-date offset and the active flag. */
import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ApiError, get, patch, post } from "../lib/api";
import type { Frequency, LegalEmployer, NewPaySchedule, PayPeriod, PaySchedule, UpdatePaySchedule, Uuid } from "../lib/types";
import { ErrorBanner, Field, PageHeader, Table } from "../components/ui";
import { can, fieldError, fmtDay, isoDay, useMe } from "./TimeEntriesPage";

const FREQUENCIES: Record<Frequency, string> = {
  weekly: "Weekly",
  biweekly: "Biweekly",
  semi_monthly: "Semi-monthly",
  monthly: "Monthly",
};

export function PaySchedulesPage() {
  const qc = useQueryClient();
  const me = useMe();
  const canManage = can(me.data, "payManage");

  const [creating, setCreating] = useState(false);
  const [editing, setEditing] = useState<PaySchedule | null>(null);
  const [selectedId, setSelectedId] = useState<Uuid | null>(null);
  const year = new Date().getFullYear();
  const [from, setFrom] = useState(`${year}-01-01`);
  const [to, setTo] = useState(`${year + 1}-12-31`);
  const [through, setThrough] = useState(isoDay(365));

  const schedules = useQuery({ queryKey: ["pay-schedules"], queryFn: () => get<PaySchedule[]>("/pay-schedules") });
  const employers = useQuery({ queryKey: ["legal-employers"], queryFn: () => get<LegalEmployer[]>("/legal-employers") });

  const periods = useQuery({
    queryKey: ["pay-schedule-periods", selectedId, from, to],
    queryFn: () => get<PayPeriod[]>(`/pay-schedules/${selectedId}/periods?from=${from}&to=${to}`),
    enabled: selectedId !== null,
  });

  const employerName = (id: Uuid) => employers.data?.find((e) => e.id === id)?.name ?? "—";

  const generate = useMutation({
    mutationFn: () => post<PayPeriod[]>(`/pay-schedules/${selectedId}/periods`, { through }),
    onSuccess: () => {
      qc.invalidateQueries({ queryKey: ["pay-schedule-periods"] });
    },
  });

  const toggle = useMutation({
    mutationFn: (s: PaySchedule) => {
      const body: UpdatePaySchedule = { active: !s.active };
      return patch<PaySchedule>(`/pay-schedules/${s.id}`, body);
    },
    onSuccess: () => qc.invalidateQueries({ queryKey: ["pay-schedules"] }),
  });

  const selected = schedules.data?.find((s) => s.id === selectedId);

  return (
    <>
      <PageHeader
        title="Pay schedules"
        action={
          canManage ? (
            <button
              onClick={() => {
                setEditing(null);
                setCreating(true);
              }}
            >
              New schedule
            </button>
          ) : undefined
        }
      />
      <ErrorBanner error={schedules.error ?? toggle.error ?? generate.error} />

      {creating && canManage && (
        <ScheduleForm
          key="new"
          employers={employers.data ?? []}
          onClose={() => setCreating(false)}
        />
      )}
      {editing && canManage && (
        <ScheduleForm
          key={editing.id}
          schedule={editing}
          employers={employers.data ?? []}
          onClose={() => setEditing(null)}
        />
      )}

      <Table<PaySchedule>
        rows={schedules.data ?? []}
        empty="No pay schedules yet."
        columns={[
          { header: "Name", cell: (s) => s.name },
          { header: "Employer", cell: (s) => employerName(s.legal_employer_id) },
          { header: "Frequency", cell: (s) => FREQUENCIES[s.frequency] },
          { header: "Anchor start", cell: (s) => fmtDay(s.anchor_start) },
          { header: "Pay date", cell: (s) => `${s.pay_day_offset_days} days after period end` },
          { header: "Active", cell: (s) => (s.active ? "Yes" : "No") },
          {
            header: "",
            cell: (s) => (
              <>
                <button className="link" onClick={() => setSelectedId(s.id)}>Periods</button>
                {canManage && (
                  <>
                    {" "}
                    <button
                      className="link"
                      onClick={() => {
                        setCreating(false);
                        setEditing(s);
                      }}
                    >
                      Edit
                    </button>{" "}
                    <button className="link" disabled={toggle.isPending} onClick={() => toggle.mutate(s)}>
                      {s.active ? "Deactivate" : "Activate"}
                    </button>
                  </>
                )}
              </>
            ),
          },
        ]}
      />

      {selected && (
        <section className="card">
          <div className="page-header">
            <h2>Periods: {selected.name}</h2>
            <button className="link" onClick={() => setSelectedId(null)}>Close</button>
          </div>
          {canManage && (
            <form
              className="row"
              onSubmit={(e) => {
                e.preventDefault();
                generate.mutate();
              }}
            >
              <Field label="Generate periods through" error={fieldError(generate.error, "through")}>
                <input type="date" required value={through} onChange={(e) => setThrough(e.target.value)} />
              </Field>
              <button type="submit" disabled={generate.isPending}>Generate periods</button>
            </form>
          )}
          <div className="row">
            <Field label="From">
              <input type="date" value={from} onChange={(e) => setFrom(e.target.value)} />
            </Field>
            <Field label="To">
              <input type="date" value={to} onChange={(e) => setTo(e.target.value)} />
            </Field>
          </div>
          <ErrorBanner error={periods.error} />
          <Table<PayPeriod>
            rows={periods.data ?? []}
            empty="No periods in this range. Generate them through a date above."
            columns={[
              { header: "Start", cell: (p) => fmtDay(p.start_date) },
              { header: "End", cell: (p) => fmtDay(p.end_date) },
              { header: "Pay date", cell: (p) => fmtDay(p.pay_date) },
              { header: "Status", cell: (p) => p.status },
            ]}
          />
        </section>
      )}
    </>
  );
}

/** Create a schedule (`schedule` undefined) or edit its name, pay-date offset and active flag. */
function ScheduleForm({
  schedule,
  employers,
  onClose,
}: {
  schedule?: PaySchedule;
  employers: LegalEmployer[];
  onClose: () => void;
}) {
  const qc = useQueryClient();
  const [name, setName] = useState(schedule?.name ?? "");
  const [employerId, setEmployerId] = useState(schedule?.legal_employer_id ?? "");
  const [frequency, setFrequency] = useState<Frequency>(schedule?.frequency ?? "biweekly");
  const [anchor, setAnchor] = useState(schedule?.anchor_start ?? isoDay());
  const [offset, setOffset] = useState(String(schedule?.pay_day_offset_days ?? 5));
  const [active, setActive] = useState(schedule?.active ?? true);

  const save = useMutation({
    mutationFn: () => {
      const days = Number(offset);
      if (schedule) {
        const body: UpdatePaySchedule = { name: name.trim(), pay_day_offset_days: days, active };
        return patch<PaySchedule>(`/pay-schedules/${schedule.id}`, body);
      }
      const body: NewPaySchedule = {
        legal_employer_id: employerId,
        name: name.trim(),
        frequency,
        anchor_start: anchor,
        pay_day_offset_days: days,
      };
      return post<PaySchedule>("/pay-schedules", body);
    },
    onSuccess: () => {
      qc.invalidateQueries({ queryKey: ["pay-schedules"] });
      onClose();
    },
  });

  const err = save.error;

  return (
    <form
      className="card form"
      onSubmit={(e) => {
        e.preventDefault();
        save.mutate();
      }}
    >
      <h2>{schedule ? `Edit ${schedule.name}` : "New pay schedule"}</h2>
      {err && !(err instanceof ApiError && err.fields.length > 0) && <ErrorBanner error={err} />}
      <Field label="Name" error={fieldError(err, "name")}>
        <input required value={name} onChange={(e) => setName(e.target.value)} />
      </Field>
      {schedule ? (
        <p className="muted">
          {FREQUENCIES[schedule.frequency]} from {fmtDay(schedule.anchor_start)}. Frequency and anchor date cannot be changed.
        </p>
      ) : (
        <>
          <Field label="Legal employer" error={fieldError(err, "legal_employer_id")}>
            <select required value={employerId} onChange={(e) => setEmployerId(e.target.value)}>
              <option value="">Choose an employer</option>
              {employers.map((x) => (
                <option key={x.id} value={x.id}>{x.name}</option>
              ))}
            </select>
          </Field>
          <div className="row">
            <Field label="Frequency" error={fieldError(err, "frequency")}>
              <select value={frequency} onChange={(e) => setFrequency(e.target.value as Frequency)}>
                {(Object.keys(FREQUENCIES) as Frequency[]).map((f) => (
                  <option key={f} value={f}>{FREQUENCIES[f]}</option>
                ))}
              </select>
            </Field>
            <Field label="Anchor start (first day of a period)" error={fieldError(err, "anchor_start")}>
              <input type="date" required value={anchor} onChange={(e) => setAnchor(e.target.value)} />
            </Field>
          </div>
        </>
      )}
      <Field label="Pay date: days after period end (0 to 31)" error={fieldError(err, "pay_day_offset_days")}>
        <input type="number" required min={0} max={31} value={offset} onChange={(e) => setOffset(e.target.value)} />
      </Field>
      {schedule && (
        <label className="field">
          <span>Active</span>
          <input type="checkbox" checked={active} onChange={(e) => setActive(e.target.checked)} />
        </label>
      )}
      <div className="row">
        <button type="submit" disabled={save.isPending}>{schedule ? "Save changes" : "Create schedule"}</button>
        <button type="button" className="link" onClick={onClose}>Cancel</button>
      </div>
    </form>
  );
}
