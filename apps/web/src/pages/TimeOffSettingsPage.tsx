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
import { Plus } from "lucide-react";
import {
  Alert,
  Button,
  Drawer,
  ErrorBanner,
  Field,
  FilterBar,
  PageHeader,
  Section,
  StatusBadge,
  Table,
  Tabs,
  humanize,
  useDrawer,
} from "../components/ui";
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

type Tab = "types" | "policies" | "holidays";

export function TimeOffSettingsPage() {
  const me = useCurrentUser();
  const configure = canConfigureTimeOff(me.data);
  const [tab, setTab] = useState<Tab>("types");
  const typeDrawer = useDrawer<TimeOffType>();
  const policyDrawer = useDrawer<TimeOffPolicy>();

  const types = useTimeOffTypes();
  const policies = useQuery({ queryKey: ["time-off-policies"], queryFn: () => get<TimeOffPolicy[]>("/time-off/policies") });
  const locations = useQuery({ queryKey: ["work-locations"], queryFn: () => get<WorkLocation[]>("/work-locations") });

  const typeName = (id: Uuid) => types.data?.find((t) => t.id === id)?.name ?? "—";
  const locationNames = (ids: Uuid[]) =>
    ids.length === 0 ? "All locations" : ids.map((id) => locations.data?.find((l) => l.id === id)?.name ?? "—").join(", ");

  const action =
    !configure ? null : tab === "types" ? (
      <Button icon={Plus} onClick={typeDrawer.openNew}>Add type</Button>
    ) : tab === "policies" && (types.data?.length ?? 0) > 0 ? (
      <Button icon={Plus} onClick={policyDrawer.openNew}>Add policy</Button>
    ) : null;

  return (
    <>
      <PageHeader title="Time off settings" description="Time off types, accrual policies and holidays." action={action} />
      <ErrorBanner error={me.error ?? types.error ?? policies.error ?? locations.error} />
      {me.data && !configure && (
        <Alert tone="info">Only owners and HR admins can change time off settings. You can view them here.</Alert>
      )}

      <Tabs<Tab>
        value={tab}
        onChange={setTab}
        tabs={[
          { key: "types", label: "Types", count: types.data?.length },
          { key: "policies", label: "Accrual policies", count: policies.data?.length },
          { key: "holidays", label: "Holidays" },
        ]}
      />

      {tab === "types" && (
        <Table
          rows={types.data ?? []}
          empty="No time off types yet."
          columns={[
            { header: "Name", cell: (t: TimeOffType) => t.name },
            { header: "Code", cell: (t: TimeOffType) => <code>{t.code}</code> },
            { header: "Paid", cell: (t: TimeOffType) => (t.paid ? "Yes" : "No") },
            { header: "Tracks balance", cell: (t: TimeOffType) => (t.tracks_balance ? "Yes" : "No") },
            { header: "Status", cell: (t: TimeOffType) => <StatusBadge status={t.active ? "active" : "inactive"} /> },
            {
              header: "",
              cell: (t: TimeOffType) =>
                configure ? (
                  <div className="row-actions">
                    <button className="link" onClick={() => typeDrawer.openWith(t)}>Edit</button>
                  </div>
                ) : null,
            },
          ]}
        />
      )}

      {tab === "policies" && (
        <Table
          rows={policies.data ?? []}
          empty="No policies yet. A policy gives workers a balance of a type."
          columns={[
            { header: "Name", cell: (p: TimeOffPolicy) => p.name },
            { header: "Type", cell: (p: TimeOffPolicy) => typeName(p.type_id) },
            { header: "Worker types", cell: (p: TimeOffPolicy) => p.worker_types.map(humanize).join(", ") },
            { header: "Locations", cell: (p: TimeOffPolicy) => locationNames(p.location_ids) },
            { header: "Accrual", cell: (p: TimeOffPolicy) => `${METHOD_LABELS[p.accrual.method]}: ${accrualSummary(p.accrual)}` },
            { header: "Cap", align: "right", cell: (p: TimeOffPolicy) => optionalHours(p.cap_minutes) },
            { header: "Carryover", align: "right", cell: (p: TimeOffPolicy) => optionalHours(p.carryover_minutes) },
            { header: "Waiting days", align: "right", cell: (p: TimeOffPolicy) => p.waiting_days },
            { header: "Status", cell: (p: TimeOffPolicy) => <StatusBadge status={p.active ? "active" : "inactive"} /> },
            {
              header: "",
              cell: (p: TimeOffPolicy) =>
                configure ? (
                  <div className="row-actions">
                    <button className="link" onClick={() => policyDrawer.openWith(p)}>Edit</button>
                  </div>
                ) : null,
            },
          ]}
        />
      )}

      {tab === "holidays" && <HolidaysSection configure={configure} />}

      <Drawer
        open={configure && typeDrawer.open}
        onClose={typeDrawer.close}
        title={typeDrawer.item ? `Edit ${typeDrawer.item.name}` : "Add a time off type"}
      >
        <TypeForm
          key={typeDrawer.item?.id ?? "new"}
          initial={typeDrawer.item ?? undefined}
          onSaved={typeDrawer.close}
          onCancel={typeDrawer.close}
        />
      </Drawer>

      <Drawer
        wide
        open={configure && policyDrawer.open}
        onClose={policyDrawer.close}
        title={policyDrawer.item ? `Edit ${policyDrawer.item.name}` : "Add an accrual policy"}
      >
        <PolicyForm
          key={policyDrawer.item?.id ?? "new"}
          initial={policyDrawer.item ?? undefined}
          types={types.data ?? []}
          locations={locations.data ?? []}
          onSaved={policyDrawer.close}
          onCancel={policyDrawer.close}
        />
      </Drawer>
    </>
  );
}

/** Create or edit a time off type. The code is fixed once created. */
function TypeForm({ initial, onSaved, onCancel }: { initial?: TimeOffType; onSaved: () => void; onCancel: () => void }) {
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
        <Field label="Code" hint="Letters and digits.">
          <input value={code} disabled={!!initial} onChange={(e) => setCode(e.target.value)} />
        </Field>
      </div>
      <div className="row actions">
        <label className="field check">
          <input type="checkbox" checked={paid} onChange={(e) => setPaid(e.target.checked)} />
          <span>Paid</span>
        </label>
        <label className="field check">
          <input type="checkbox" checked={tracks} onChange={(e) => setTracks(e.target.checked)} />
          <span>Tracks a balance</span>
        </label>
        {initial && (
          <label className="field check">
            <input type="checkbox" checked={active} onChange={(e) => setActive(e.target.checked)} />
            <span>Active</span>
          </label>
        )}
      </div>
      <div className="form-actions">
        <button type="submit" disabled={save.isPending || name.trim() === "" || (!initial && code.trim() === "")}>
          {initial ? "Save type" : "Add type"}
        </button>
        <Button variant="secondary" onClick={onCancel}>Cancel</Button>
      </div>
    </form>
  );
}

/** Create or edit a policy. The type is fixed once created. Empty hours fields mean no cap or carryover. */
function PolicyForm({
  initial,
  types,
  locations,
  onSaved,
  onCancel,
}: {
  initial?: TimeOffPolicy;
  types: TimeOffType[];
  locations: WorkLocation[];
  onSaved: () => void;
  onCancel: () => void;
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
            <input type="checkbox" checked={workerTypes.includes(w.value)} onChange={() => setWorkerTypes(toggle(workerTypes, w.value))} />
            <span>{w.label}</span>
          </label>
        ))}
      </fieldset>
      <fieldset className="checks">
        <legend>Work locations (none checked means all)</legend>
        {locations.map((l) => (
          <label key={l.id} className="field">
            <input type="checkbox" checked={locationIds.includes(l.id)} onChange={() => setLocationIds(toggle(locationIds, l.id))} />
            <span>{l.name}</span>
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
        <label className="field check">
          <input type="checkbox" checked={active} onChange={(e) => setActive(e.target.checked)} />
          <span>Active</span>
        </label>
      )}
      <div className="form-actions">
        <button type="submit" disabled={save.isPending || name.trim() === "" || typeId === "" || workerTypes.length === 0}>
          {initial ? "Save policy" : "Add policy"}
        </button>
        <Button variant="secondary" onClick={onCancel}>Cancel</Button>
      </div>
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
  const [adding, setAdding] = useState(false);
  const closeAdd = () => {
    setAdding(false);
    add.reset();
  };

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
      closeAdd();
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
    <>
      <FilterBar>
        <Field label="Year">
          <input type="number" min={1900} max={2100} value={year} onChange={(e) => setYear(Number(e.target.value))} />
        </Field>
        {configure && (
          <>
            <span className="spacer" />
            <Button variant="secondary" icon={Plus} onClick={() => setAdding(true)}>Add holiday</Button>
          </>
        )}
      </FilterBar>
      <ErrorBanner error={holidays.error ?? employers.error} />
      <Table
        rows={holidays.data ?? []}
        empty={`No holidays in ${year}.`}
        columns={[
          { header: "Date", cell: (h: Holiday) => <span className="nowrap">{h.date}</span> },
          { header: "Name", cell: (h: Holiday) => h.name },
          { header: "Paid", cell: (h: Holiday) => (h.paid ? "Yes" : "No") },
          { header: "Applies to", cell: (h: Holiday) => employerName(h.legal_employer_id) },
        ]}
      />

      {configure && (
        <>
          <Drawer open={adding} onClose={closeAdd} title="Add a holiday">
          <form className="form" onSubmit={submitAdd}>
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
            </div>
            <label className="field check">
              <input type="checkbox" checked={paid} onChange={(e) => setPaid(e.target.checked)} />
              <span>Paid</span>
            </label>
            <div className="form-actions">
              <button type="submit" disabled={add.isPending || date === "" || name.trim() === ""}>Add holiday</button>
              <Button variant="secondary" onClick={closeAdd}>Cancel</Button>
            </div>
          </form>
          </Drawer>

          <Section title="Federal holidays" description={`Add the US federal holidays for ${year} to one legal employer.`}>
            <ErrorBanner error={federal.error ? errorText(federal.error) : null} />
            {federalMessage && <Alert tone="success">{federalMessage}</Alert>}
            <div className="toolbar">
              <Field label="Legal employer">
                <select value={federalEmployer} onChange={(e) => setFederalEmployer(e.target.value)}>
                  <option value="">Choose a legal employer</option>
                  {employers.data?.map((e) => <option key={e.id} value={e.id}>{e.name}</option>)}
                </select>
              </Field>
              <Button
                variant="secondary"
                disabled={federal.isPending || federalEmployer === ""}
                onClick={() => federal.mutate()}
              >
                Add federal holidays for {year}
              </Button>
            </div>
          </Section>
        </>
      )}
    </>
  );
}
