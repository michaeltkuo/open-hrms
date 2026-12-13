/** New shift form (WP-311) plus the schedule helpers shared by the scheduling pages:
 * zone-aware date and time formatting, money and hours display, and role checks. */
import { useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { api, ApiError } from "../lib/api";
import type {
  AccessRole,
  AccountUser,
  Cents,
  Event,
  JobRole,
  NewShift,
  PayBasis,
  PayLineInput,
  Shift,
  Uuid,
  WorkLocation,
} from "../lib/types";
import { Button, ErrorBanner, Field, humanize } from "./ui";

/** Roles that may create, change and publish schedules (Permission::SchedulesWrite). */
const WRITE_ROLES: AccessRole[] = ["owner", "hr_admin", "manager"];
/** Roles that may read schedules (Permission::SchedulesRead). */
const READ_ROLES: AccessRole[] = ["owner", "hr_admin", "payroll_admin", "manager", "accountant"];

/** True when the user may create, change and publish schedules. Hide write actions otherwise. */
export const canWriteSchedule = (user: AccountUser | undefined): boolean =>
  !!user && user.roles.some((r) => WRITE_ROLES.includes(r));

/** True when the user may read schedules and the shift board. */
export const canReadSchedule = (user: AccountUser | undefined): boolean =>
  !!user && user.roles.some((r) => READ_ROLES.includes(r));

/** Offset in ms of `tz` from UTC at the given instant (wall clock minus UTC). */
function zoneOffsetMs(instantMs: number, tz: string): number {
  const parts = new Intl.DateTimeFormat("en-US", {
    timeZone: tz,
    hourCycle: "h23",
    year: "numeric",
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
  }).formatToParts(new Date(instantMs));
  const n = (t: Intl.DateTimeFormatPartTypes) => Number(parts.find((p) => p.type === t)?.value ?? 0);
  const wallAsUtc = Date.UTC(n("year"), n("month") - 1, n("day"), n("hour"), n("minute"), n("second"));
  return wallAsUtc - Math.floor(instantMs / 1000) * 1000;
}

/** Converts a wall-clock "YYYY-MM-DDTHH:mm" in IANA zone `tz` to an RFC 3339 UTC instant. */
export function zonedLocalToUtc(local: string, tz: string): string {
  const [datePart, timePart = "00:00"] = local.split("T");
  const [y, mo, d] = datePart.split("-").map(Number);
  const [h, mi] = timePart.split(":").map(Number);
  const wall = Date.UTC(y, mo - 1, d, h, mi);
  const first = wall - zoneOffsetMs(wall, tz);
  return new Date(wall - zoneOffsetMs(first, tz)).toISOString();
}

/** Wall-clock "YYYY-MM-DDTHH:mm" in zone `tz` for a UTC instant (the value a datetime-local input takes). */
export function utcToZonedLocal(iso: string, tz: string): string {
  const parts = new Intl.DateTimeFormat("en-US", {
    timeZone: tz,
    hourCycle: "h23",
    year: "numeric",
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
  }).formatToParts(new Date(iso));
  const get = (t: Intl.DateTimeFormatPartTypes) => parts.find((p) => p.type === t)?.value ?? "";
  return `${get("year")}-${get("month")}-${get("day")}T${get("hour")}:${get("minute")}`;
}

/** Work date "YYYY-MM-DD" of a UTC instant in zone `tz`. */
export function dateInZone(iso: string, tz: string): string {
  return utcToZonedLocal(iso, tz).slice(0, 10);
}

/** Clock time such as "2:00 PM" in zone `tz`. */
export function timeInZone(iso: string, tz: string): string {
  return new Intl.DateTimeFormat("en-US", { timeZone: tz, hour: "numeric", minute: "2-digit" }).format(new Date(iso));
}

/** "2:00 PM – 10:00 PM" in zone `tz`, with the zone abbreviation. */
export function rangeInZone(startIso: string, endIso: string, tz: string): string {
  const zone = new Intl.DateTimeFormat("en-US", { timeZone: tz, timeZoneName: "short" })
    .formatToParts(new Date(startIso))
    .find((p) => p.type === "timeZoneName")?.value ?? tz;
  return `${timeInZone(startIso, tz)} – ${timeInZone(endIso, tz)} ${zone}`;
}

/** Cents as dollars: 123456 becomes "$1,234.56". */
export function money(c: Cents): string {
  return (c / 100).toLocaleString("en-US", { style: "currency", currency: "USD" });
}

/** Minutes as hours with two decimals: 90 becomes "1.50 h". */
export function hours(minutes: number): string {
  return `${(minutes / 60).toFixed(2)} h`;
}

/** Scheduled length of a shift in hours, net of the unpaid break. */
export function shiftNetHours(shift: Shift): string {
  const minutes = (Date.parse(shift.ends_at) - Date.parse(shift.starts_at)) / 60000 - shift.unpaid_break_minutes;
  return hours(minutes);
}

/** Message for a failed request, with the server's per-field messages appended when it sent any. */
export function errorMessage(e: unknown): string {
  if (!(e instanceof ApiError)) return String(e);
  const detail = e.fields.map((f) => f.message).join(" ");
  return detail ? `${e.message}: ${detail}` : e.message;
}

/** Props for the new shift form. `defaults` pre-fills fields; the event is optional. */
interface ShiftFormProps {
  locations: WorkLocation[];
  roles: JobRole[];
  events: Event[];
  defaults?: { event_id?: Uuid; location_id?: Uuid; date?: string };
  onSaved: (shift: Shift) => void;
  onCancel: () => void;
}

const PAY_BASES: PayBasis[] = ["hourly", "per_shift", "per_event", "daily", "salary", "project_fee"];

/** Form to create one shift. Local times are read in the chosen location's time zone and sent as UTC.
 * Render it inside a Drawer titled "New shift". */
export function ShiftForm({ locations, roles, events, defaults, onSaved, onCancel }: ShiftFormProps) {
  const qc = useQueryClient();
  const [eventId, setEventId] = useState<Uuid | "">(defaults?.event_id ?? "");
  const [locationId, setLocationId] = useState<Uuid | "">(defaults?.location_id ?? locations[0]?.id ?? "");
  const [roleId, setRoleId] = useState<Uuid | "">(roles[0]?.id ?? "");
  const [start, setStart] = useState(defaults?.date ? `${defaults.date}T09:00` : "");
  const [end, setEnd] = useState(defaults?.date ? `${defaults.date}T17:00` : "");
  const [headcount, setHeadcount] = useState("1");
  const [overridePay, setOverridePay] = useState(false);
  const [basis, setBasis] = useState<PayBasis>("per_shift");
  const [amount, setAmount] = useState("");
  const [localError, setLocalError] = useState<string | null>(null);

  const location = locations.find((l) => l.id === locationId);

  const save = useMutation({
    mutationFn: (body: NewShift) => api<Shift>("POST", "/shifts", body),
    onSuccess: (shift) => {
      qc.invalidateQueries({ queryKey: ["shifts"] });
      qc.invalidateQueries({ queryKey: ["event-shifts"] });
      onSaved(shift);
    },
  });

  const submit = () => {
    setLocalError(null);
    if (!location) return setLocalError("Choose a location.");
    if (!roleId) return setLocalError("Choose a role.");
    if (!start || !end) return setLocalError("Enter a start and an end time.");
    const count = Number(headcount);
    if (!Number.isInteger(count) || count < 1) return setLocalError("Headcount must be a whole number of at least 1.");

    let pay: PayLineInput | null = null;
    if (overridePay) {
      const dollars = Number(amount);
      if (amount.trim() === "" || !Number.isFinite(dollars) || dollars < 0) {
        return setLocalError("Enter a pay amount in dollars.");
      }
      pay = { role_id: roleId, basis, amount: Math.round(dollars * 100) };
    }

    save.mutate({
      event_id: eventId || null,
      location_id: location.id,
      role_id: roleId,
      starts_at: zonedLocalToUtc(start, location.time_zone),
      ends_at: zonedLocalToUtc(end, location.time_zone),
      headcount: count,
      pay_override: pay,
    });
  };

  const fieldError = (name: string) => (save.error instanceof ApiError ? save.error.field(name) : undefined);

  return (
    <form
      className="form shift-form"
      onSubmit={(e) => {
        e.preventDefault();
        submit();
      }}
    >
      <ErrorBanner error={localError ?? save.error} />
      <div className="row">
        <Field label="Event (optional)" error={fieldError("event_id")}>
          <select value={eventId} onChange={(e) => setEventId(e.target.value)}>
            <option value="">No event</option>
            {events.map((ev) => (
              <option key={ev.id} value={ev.id}>
                {ev.name}
              </option>
            ))}
          </select>
        </Field>
        <Field label="Location" error={fieldError("location_id")}>
          <select value={locationId} onChange={(e) => setLocationId(e.target.value)}>
            {locations.map((l) => (
              <option key={l.id} value={l.id}>
                {l.name}
              </option>
            ))}
          </select>
        </Field>
        <Field label="Role" error={fieldError("role_id")}>
          <select value={roleId} onChange={(e) => setRoleId(e.target.value)}>
            {roles.map((r) => (
              <option key={r.id} value={r.id}>
                {r.name}
              </option>
            ))}
          </select>
        </Field>
      </div>
      <div className="row">
        <Field label={`Start (${location?.time_zone ?? "location time"})`} error={fieldError("starts_at")}>
          <input type="datetime-local" value={start} onChange={(e) => setStart(e.target.value)} />
        </Field>
        <Field label={`End (${location?.time_zone ?? "location time"})`} error={fieldError("ends_at")}>
          <input type="datetime-local" value={end} onChange={(e) => setEnd(e.target.value)} />
        </Field>
        <Field label="Headcount" error={fieldError("headcount")}>
          <input type="number" min={1} value={headcount} onChange={(e) => setHeadcount(e.target.value)} />
        </Field>
      </div>
      <label className="field check">
        <input type="checkbox" checked={overridePay} onChange={(e) => setOverridePay(e.target.checked)} />
        <span>Override pay for this shift</span>
      </label>
      {overridePay && (
        <div className="row">
          <Field label="Pay basis" error={fieldError("pay_override")}>
            <select value={basis} onChange={(e) => setBasis(e.target.value as PayBasis)}>
              {PAY_BASES.map((b) => (
                <option key={b} value={b}>
                  {humanize(b)}
                </option>
              ))}
            </select>
          </Field>
          <Field label="Amount (USD)">
            <input type="number" min={0} step="0.01" value={amount} onChange={(e) => setAmount(e.target.value)} />
          </Field>
        </div>
      )}
      <div className="form-actions">
        <button type="submit" disabled={save.isPending}>
          {save.isPending ? "Saving…" : "Create shift"}
        </button>
        <Button variant="secondary" onClick={onCancel}>
          Cancel
        </Button>
      </div>
    </form>
  );
}
