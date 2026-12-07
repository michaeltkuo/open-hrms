/** Time off settings (WP-411): types, policies (accrual, cap, carryover, waiting period, worker types and locations)
 * and holidays per year, including "Add federal holidays" for a legal employer. Only owners and HR admins can change
 * these; everyone else who can open the page sees the lists read-only. */
import { useState, type FormEvent } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { get, patch, post } from "../lib/api";
import type {
  AccrualMethod,
  Holiday,
  InstallFederalHolidays,
  LegalEmployer,
  NewHoliday,
  NewTimeOffPolicy,
  NewTimeOffType,
  TimeOffPolicy,
  TimeOffType,
  UpdateTimeOffPolicy,
  UpdateTimeOffType,
  Uuid,
  WorkLocation,
  WorkerType,
} from "../lib/types";
import { ErrorBanner, Field, PageHeader, Table } from "../components/ui";
import {
  canConfigureTimeOff,
  errorText,
  hours,
  toMinutes,
  useCurrentUser,
  useTimeOffTypes,
} from "../components/TimeOffPanel";

const WORKER_TYPES: { value: WorkerType; label: string }[] = [
  { value: "employee", label: "Employee" },
  { value: "contractor", label: "Contractor" },
];

const METHOD_LABELS: Record<AccrualMethod["method"], string> = {
  per_hour_worked: "Per hour worked",
  per_pay_period: "Per pay period",
  annual_grant: "Annual grant",
  none: "None (manual only)",
};

const MONTHS = [
  "January", "February", "March", "April", "May", "June",
  "July", "August", "September", "October", "November", "December",
];

/** One-line description of an accrual method for the policies table. */
function accrualSummary(a: AccrualMethod): string {
  switch (a.method) {
    case "per_hour_worked":
      return `${a.minutes_per_hour_worked} min per hour worked`;
    case "per_pay_period":
      return `${hours(a.minutes)} h per pay period`;
    case "annual_grant":
      return `${hours(a.minutes)} h on ${MONTHS[a.grant_month - 1] ?? a.grant_month} ${a.grant_day}`;
    case "none":
      return "None";
  }
}

const optionalHours = (minutes: number | null) => (minutes === null ? "—" : `${hours(minutes)} h`);

export function TimeOffSettingsPage() {
  const me = useCurrentUser();
  const configure = canConfigureTimeOff(me.data);
  const [editingType, setEditingType] = useState<TimeOffType | null>(null);
  const [editingPolicy, setEditingPolicy] = useState<TimeOffPolicy | null>(null);
  // Changing a key remounts a create form, which clears it after a save.
  const [createKey, setCreateKey] = useState(0);

  const types = useTimeOffTypes();
  const policies = useQuery({ queryKey: ["time-off-policies"], queryFn: () => get<TimeOffPolicy[]>("/time-off/policies") });
  const locations = useQuery({ queryKey: ["work-locations"], queryFn: () => get<WorkLocation[]>("/work-locations") });

  const typeName = (id: Uuid) => types.data?.find((t) => t.id === id)?.name ?? "—";
  const locationNames = (ids: Uuid[]) =>
    ids.length === 0 ? "All locations" : ids.map((id) => locations.data?.find((l) => l.id === id)?.name ?? "—").join(", ");

  return (
    <>
      <PageHeader title="Time off settings" />
      <ErrorBanner error={me.error ?? types.error ?? policies.error ?? locations.error} />
      {me.data && !configure && (
        <p className="muted">Only owners and HR admins can change time off settings. You can view them here.</p>
      )}

      <section className="card">
        <h2>Time off types</h2>
        <Table
          rows={types.data ?? []}
          empty="No time off types yet."
          columns={[
            { header: "Name", cell: (t: TimeOffType) => t.name },
            { header: "Code", cell: (t: TimeOffType) => t.code },
            { header: "Paid", cell: (t: TimeOffType) => (t.paid ? "Yes" : "No") },
            { header: "Tracks balance", cell: (t: TimeOffType) => (t.tracks_balance ? "Yes" : "No") },
            { header: "Status", cell: (t: TimeOffType) => (t.active ? "Active" : "Inactive") },
            {
              header: "",
              cell: (t: TimeOffType) =>
                configure ? <button className="link" onClick={() => setEditingType(t)}>Edit</button> : null,
            },
          ]}
        />
        {configure && (
          <>
            <h2 style={{ marginTop: 20 }}>Add a type</h2>
            <TypeForm key={`create-type-${createKey}`} onSaved={() => setCreateKey((k) => k + 1)} />
          </>
        )}
        {configure && editingType && (
          <>
            <h2 style={{ marginTop: 20 }}>Edit {editingType.name}</h2>
            <TypeForm key={editingType.id} initial={editingType} onSaved={() => setEditingType(null)} />
          </>
        )}
      </section>

      <section className="card">
        <h2>Accrual policies</h2>
        <Table
          rows={policies.data ?? []}
          empty="No policies yet. A policy gives workers a balance of a type."
          columns={[
            { header: "Name", cell: (p: TimeOffPolicy) => p.name },
            { header: "Type", cell: (p: TimeOffPolicy) => typeName(p.type_id) },
            { header: "Worker types", cell: (p: TimeOffPolicy) => p.worker_types.join(", ") },
            { header: "Locations", cell: (p: TimeOffPolicy) => locationNames(p.location_ids) },
            { header: "Accrual", cell: (p: TimeOffPolicy) => `${METHOD_LABELS[p.accrual.method]}: ${accrualSummary(p.accrual)}` },
            { header: "Cap", cell: (p: TimeOffPolicy) => optionalHours(p.cap_minutes) },
            { header: "Carryover", cell: (p: TimeOffPolicy) => optionalHours(p.carryover_minutes) },
            { header: "Waiting days", cell: (p: TimeOffPolicy) => p.waiting_days },
            { header: "Status", cell: (p: TimeOffPolicy) => (p.active ? "Active" : "Inactive") },
            {
              header: "",
              cell: (p: TimeOffPolicy) =>
                configure ? <button className="link" onClick={() => setEditingPolicy(p)}>Edit</button> : null,
            },
          ]}
        />
        {configure && (types.data?.length ?? 0) > 0 && (
          <>
            <h2 style={{ marginTop: 20 }}>Add a policy</h2>
            <PolicyForm key={`create-policy-${createKey}`} types={types.data ?? []} locations={locations.data ?? []} onSaved={() => setCreateKey((k) => k + 1)} />
          </>
        )}
        {configure && editingPolicy && (
          <>
            <h2 style={{ marginTop: 20 }}>Edit {editingPolicy.name}</h2>
            <PolicyForm
              key={editingPolicy.id}
              initial={editingPolicy}
              types={types.data ?? []}
              locations={locations.data ?? []}
              onSaved={() => setEditingPolicy(null)}
            />
          </>
        )}
      </section>

      <HolidaysSection configure={configure} />
    </>
  );
}

/** Create or edit a time off type. The code is fixed once created. */
function TypeForm({ initial, onSaved }: { initial?: TimeOffType; onSaved: () => void }) {
  const qc = useQueryClient();
  const [name, setName] = useState(initial?.name ?? "");
  const [code, setCode] = useState(initial?.code ?? "");
  const [paid, setPaid] = useState(initial?.paid ?? true);
  const [tracks, setTracks] = useState(initial?.tracks_balance ?? true);
  const [active, setActive] = useState(initial?.active ?? true);

  const save = useMutation({
    mutationFn: () =>
      initial
        ? patch<TimeOffType>(`/time-off/types/${initial.id}`, { name, paid, tracks_balance: tracks, active } satisfies UpdateTimeOffType)
        : post<TimeOffType>("/time-off/types", { name, code, paid, tracks_balance: tracks } satisfies NewTimeOffType),
    onSuccess: () => {
      qc.invalidateQueries({ queryKey: ["time-off-types"] });
      qc.invalidateQueries({ queryKey: ["time-off-balances"] });
      onSaved();
    },
  });

  const submit = (e: FormEvent) => {
    e.preventDefault();
    save.mutate();
  };

  return (
    <form className="form" onSubmit={submit}>
      <ErrorBanner error={save.error ? errorText(save.error) : null} />
      <div className="row">
        <Field label="Name">
          <input value={name} onChange={(e) => setName(e.target.value)} />
        </Field>
        <Field label="Code (letters and digits)">
          <input value={code} disabled={!!initial} onChange={(e) => setCode(e.target.value)} />
        </Field>
      </div>
      <div className="row">
        <label className="field">
          <span>
            <input type="checkbox" checked={paid} onChange={(e) => setPaid(e.target.checked)} style={{ width: "auto", marginRight: 6 }} />
            Paid
          </span>
        </label>
        <label className="field">
          <span>
            <input type="checkbox" checked={tracks} onChange={(e) => setTracks(e.target.checked)} style={{ width: "auto", marginRight: 6 }} />
            Tracks a balance
          </span>
        </label>
        {initial && (
          <label className="field">
            <span>
              <input type="checkbox" checked={active} onChange={(e) => setActive(e.target.checked)} style={{ width: "auto", marginRight: 6 }} />
              Active
            </span>
          </label>
        )}
      </div>
      <button type="submit" disabled={save.isPending || name.trim() === "" || (!initial && code.trim() === "")}>
        {initial ? "Save type" : "Add type"}
      </button>
    </form>
  );
}

/** Create or edit a policy. The type is fixed once created. Empty hours fields mean no cap or carryover. */
function PolicyForm({
  initial,
  types,
  locations,
  onSaved,
}: {
  initial?: TimeOffPolicy;
  types: TimeOffType[];
  locations: WorkLocation[];
  onSaved: () => void;
}) {
  const qc = useQueryClient();
  const a = initial?.accrual;
  const [typeId, setTypeId] = useState(initial?.type_id ?? types[0]?.id ?? "");
  const [name, setName] = useState(initial?.name ?? "");
  const [workerTypes, setWorkerTypes] = useState<WorkerType[]>(initial?.worker_types ?? ["employee"]);
  const [locationIds, setLocationIds] = useState<Uuid[]>(initial?.location_ids ?? []);
  const [method, setMethod] = useState<AccrualMethod["method"]>(a?.method ?? "per_pay_period");
  // Rate in the unit the method uses: minutes per hour worked, or hours per period or grant.
  const [rate, setRate] = useState(
    a?.method === "per_hour_worked" ? String(a.minutes_per_hour_worked) : a && "minutes" in a ? hours(a.minutes) : "",
  );
  const [grantMonth, setGrantMonth] = useState(String(a?.method === "annual_grant" ? a.grant_month : 1));
  const [grantDay, setGrantDay] = useState(String(a?.method === "annual_grant" ? a.grant_day : 1));
  const [cap, setCap] = useState(initial?.cap_minutes != null ? hours(initial.cap_minutes) : "");
  const [carryover, setCarryover] = useState(initial?.carryover_minutes != null ? hours(initial.carryover_minutes) : "");
  const [waiting, setWaiting] = useState(String(initial?.waiting_days ?? 0));
  const [active, setActive] = useState(initial?.active ?? true);

  const buildAccrual = (): AccrualMethod => {
    switch (method) {
      case "per_hour_worked":
        return { method, minutes_per_hour_worked: Math.round(Number(rate)) };
      case "per_pay_period":
        return { method, minutes: toMinutes(rate) ?? 0 };
      case "annual_grant":
        return { method, minutes: toMinutes(rate) ?? 0, grant_month: Number(grantMonth), grant_day: Number(grantDay) };
      case "none":
        return { method };
    }
  };

  const save = useMutation({
    mutationFn: () => {
      const common = {
        name,
        accrual: buildAccrual(),
        worker_types: workerTypes,
        location_ids: locationIds,
        cap_minutes: toMinutes(cap),
        carryover_minutes: toMinutes(carryover),
        waiting_days: Number(waiting),
      };
      return initial
        ? patch<TimeOffPolicy>(`/time-off/policies/${initial.id}`, { ...common, active } satisfies UpdateTimeOffPolicy)
        : post<TimeOffPolicy>("/time-off/policies", { ...common, type_id: typeId } satisfies NewTimeOffPolicy);
    },
    onSuccess: () => {
      qc.invalidateQueries({ queryKey: ["time-off-policies"] });
      qc.invalidateQueries({ queryKey: ["time-off-balances"] });
      onSaved();
    },
  });

  const toggle = <T,>(list: T[], item: T) => (list.includes(item) ? list.filter((x) => x !== item) : [...list, item]);

  const submit = (e: FormEvent) => {
    e.preventDefault();
    save.mutate();
  };

  return (
    <form className="form" onSubmit={submit}>
      <ErrorBanner error={save.error ? errorText(save.error) : null} />
      <div className="row">
        <Field label="Name">
          <input value={name} onChange={(e) => setName(e.target.value)} />
        </Field>
        <label className="field">
          <span>Type</span>
          <select value={typeId} disabled={!!initial} onChange={(e) => setTypeId(e.target.value)}>
            {types.map((t) => <option key={t.id} value={t.id}>{t.name}</option>)}
          </select>
        </label>
      </div>
      <fieldset className="checks">
        <legend>Worker types</legend>
        {WORKER_TYPES.map((w) => (
          <label key={w.value} className="field">
            <span>
              <input type="checkbox" checked={workerTypes.includes(w.value)} onChange={() => setWorkerTypes(toggle(workerTypes, w.value))} style={{ width: "auto", marginRight: 6 }} />
              {w.label}
            </span>
          </label>
        ))}
      </fieldset>
      <fieldset className="checks">
        <legend>Work locations (none checked means all)</legend>
        {locations.map((l) => (
          <label key={l.id} className="field">
            <span>
              <input type="checkbox" checked={locationIds.includes(l.id)} onChange={() => setLocationIds(toggle(locationIds, l.id))} style={{ width: "auto", marginRight: 6 }} />
              {l.name}
            </span>
          </label>
        ))}
      </fieldset>
      <div className="row">
        <label className="field">
          <span>Accrual method</span>
          <select value={method} onChange={(e) => setMethod(e.target.value as AccrualMethod["method"])}>
            {(Object.keys(METHOD_LABELS) as AccrualMethod["method"][]).map((m) => (
              <option key={m} value={m}>{METHOD_LABELS[m]}</option>
            ))}
          </select>
        </label>
        {method === "per_hour_worked" && (
          <Field label="Minutes earned per hour worked">
            <input type="number" min={0} step={1} value={rate} onChange={(e) => setRate(e.target.value)} />
          </Field>
        )}
        {(method === "per_pay_period" || method === "annual_grant") && (
          <Field label="Hours granted">
            <input type="number" min={0} step={0.25} value={rate} onChange={(e) => setRate(e.target.value)} />
          </Field>
        )}
      </div>
      {method === "annual_grant" && (
        <div className="row">
          <label className="field">
            <span>Grant month</span>
            <select value={grantMonth} onChange={(e) => setGrantMonth(e.target.value)}>
              {MONTHS.map((m, i) => <option key={m} value={i + 1}>{m}</option>)}
            </select>
          </label>
          <Field label="Grant day">
            <input type="number" min={1} max={31} value={grantDay} onChange={(e) => setGrantDay(e.target.value)} />
          </Field>
        </div>
      )}
      <div className="row">
        <Field label="Cap in hours (blank for none)">
          <input type="number" min={0} step={0.25} value={cap} onChange={(e) => setCap(e.target.value)} />
        </Field>
        <Field label="Carryover in hours (blank for none)">
          <input type="number" min={0} step={0.25} value={carryover} onChange={(e) => setCarryover(e.target.value)} />
        </Field>
        <Field label="Waiting period (days)">
          <input type="number" min={0} step={1} value={waiting} onChange={(e) => setWaiting(e.target.value)} />
        </Field>
      </div>
      {initial && (
        <label className="field">
          <span>
            <input type="checkbox" checked={active} onChange={(e) => setActive(e.target.checked)} style={{ width: "auto", marginRight: 6 }} />
            Active
          </span>
        </label>
      )}
      <button type="submit" disabled={save.isPending || name.trim() === "" || typeId === "" || workerTypes.length === 0}>
        {initial ? "Save policy" : "Add policy"}
      </button>
    </form>
  );
}

/** Holidays for one year, a form to add one, and "Add federal holidays" for a legal employer. */
function HolidaysSection({ configure }: { configure: boolean }) {
  const qc = useQueryClient();
  const [year, setYear] = useState(new Date().getUTCFullYear());
  const [date, setDate] = useState("");
  const [name, setName] = useState("");
  const [paid, setPaid] = useState(true);
  const [employerId, setEmployerId] = useState("");
  const [federalEmployer, setFederalEmployer] = useState("");
  const [federalMessage, setFederalMessage] = useState<string | null>(null);

  const holidays = useQuery({ queryKey: ["holidays", year], queryFn: () => get<Holiday[]>(`/holidays?year=${year}`) });
  const employers = useQuery({ queryKey: ["legal-employers"], queryFn: () => get<LegalEmployer[]>("/legal-employers") });

  const employerName = (id: Uuid | null) =>
    id === null ? "All employers" : employers.data?.find((e) => e.id === id)?.name ?? "—";

  const add = useMutation({
    mutationFn: () =>
      post<Holiday>("/holidays", {
        legal_employer_id: employerId || null,
        date,
        name,
        paid,
      } satisfies NewHoliday),
    onSuccess: () => {
      setDate("");
      setName("");
      qc.invalidateQueries({ queryKey: ["holidays"] });
    },
  });

  const federal = useMutation({
    mutationFn: () =>
      post<Holiday[]>("/holidays/federal", { year, legal_employer_id: federalEmployer } satisfies InstallFederalHolidays),
    onSuccess: (added) => {
      setFederalMessage(
        added.length === 0
          ? `All federal holidays for ${year} are already listed.`
          : `Added ${added.length} federal holiday${added.length === 1 ? "" : "s"} for ${year}.`,
      );
      qc.invalidateQueries({ queryKey: ["holidays"] });
    },
    onError: () => setFederalMessage(null),
  });

  const submitAdd = (e: FormEvent) => {
    e.preventDefault();
    add.mutate();
  };

  return (
    <section className="card">
      <h2>Holidays</h2>
      <div className="row">
        <label className="field">
          <span>Year</span>
          <input type="number" min={1900} max={2100} value={year} onChange={(e) => setYear(Number(e.target.value))} />
        </label>
      </div>
      <ErrorBanner error={holidays.error ?? employers.error} />
      <Table
        rows={holidays.data ?? []}
        empty={`No holidays in ${year}.`}
        columns={[
          { header: "Date", cell: (h: Holiday) => h.date },
          { header: "Name", cell: (h: Holiday) => h.name },
          { header: "Paid", cell: (h: Holiday) => (h.paid ? "Yes" : "No") },
          { header: "Applies to", cell: (h: Holiday) => employerName(h.legal_employer_id) },
        ]}
      />

      {configure && (
        <>
          <form className="form" style={{ marginTop: 20 }} onSubmit={submitAdd}>
            <h2>Add a holiday</h2>
            <ErrorBanner error={add.error ? errorText(add.error) : null} />
            <div className="row">
              <Field label="Date">
                <input type="date" value={date} onChange={(e) => setDate(e.target.value)} />
              </Field>
              <Field label="Name">
                <input value={name} onChange={(e) => setName(e.target.value)} />
              </Field>
            </div>
            <div className="row">
              <label className="field">
                <span>Applies to</span>
                <select value={employerId} onChange={(e) => setEmployerId(e.target.value)}>
                  <option value="">All employers</option>
                  {employers.data?.map((e) => <option key={e.id} value={e.id}>{e.name}</option>)}
                </select>
              </label>
              <label className="field">
                <span>
                  <input type="checkbox" checked={paid} onChange={(e) => setPaid(e.target.checked)} style={{ width: "auto", marginRight: 6 }} />
                  Paid
                </span>
              </label>
            </div>
            <button type="submit" disabled={add.isPending || date === "" || name.trim() === ""}>Add holiday</button>
          </form>

          <div className="form" style={{ marginTop: 20 }}>
            <h2>Federal holidays</h2>
            <ErrorBanner error={federal.error ? errorText(federal.error) : null} />
            <div className="row">
              <label className="field">
                <span>Legal employer</span>
                <select value={federalEmployer} onChange={(e) => setFederalEmployer(e.target.value)}>
                  <option value="">Choose a legal employer</option>
                  {employers.data?.map((e) => <option key={e.id} value={e.id}>{e.name}</option>)}
                </select>
              </label>
            </div>
            {federalMessage && <p className="muted">{federalMessage}</p>}
            <button
              type="button"
              disabled={federal.isPending || federalEmployer === ""}
              onClick={() => federal.mutate()}
            >
              Add federal holidays for {year}
            </button>
          </div>
        </>
      )}
    </section>
  );
}
