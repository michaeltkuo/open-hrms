/** Schedule (WP-311): a Sunday-to-Saturday week of events and shifts, with filters, a new event form,
 * a new shift form and publishing of draft shifts. */
import { useMemo, useState } from "react";
import { Link } from "react-router-dom";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { get, post } from "../lib/api";
import type { AccountUser, Event, JobRole, NewEvent, Shift, ShiftView, Uuid, WorkLocation } from "../lib/types";
import { CalendarPlus, ChevronLeft, ChevronRight, Plus } from "lucide-react";
import { Button, Drawer, ErrorBanner, Field, FilterBar, PageHeader, StatusBadge } from "../components/ui";
import {
  ShiftForm,
  canWriteSchedule,
  dateInZone,
  rangeInZone,
  shiftNetHours,
} from "../components/ShiftForm";

/** Adds whole days to a "YYYY-MM-DD" date, using calendar arithmetic only (no time zone shifts). */
const addDays = (ymd: string, n: number): string => {
  const [y, m, d] = ymd.split("-").map(Number);
  return new Date(Date.UTC(y, m - 1, d + n)).toISOString().slice(0, 10);
};

/** Today's date in the browser's zone as "YYYY-MM-DD". */
const todayYmd = (): string => {
  const now = new Date();
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${now.getFullYear()}-${pad(now.getMonth() + 1)}-${pad(now.getDate())}`;
};

/** The Sunday on or before a "YYYY-MM-DD" date. */
const startOfWeek = (ymd: string): string => {
  const [y, m, d] = ymd.split("-").map(Number);
  return addDays(ymd, -new Date(Date.UTC(y, m - 1, d)).getUTCDay());
};

/** Formats a "YYYY-MM-DD" date for display. */
const showDay = (ymd: string, opts: Intl.DateTimeFormatOptions): string => {
  const [y, m, d] = ymd.split("-").map(Number);
  return new Date(Date.UTC(y, m - 1, d)).toLocaleDateString("en-US", { timeZone: "UTC", ...opts });
};

/** Reads a field error off a failed mutation, if the server rejected that field. */
const fieldError = (error: unknown, name: string): string | undefined => {
  if (error && typeof error === "object" && "fields" in error) {
    const fields = (error as { fields: { field: string; message: string }[] }).fields;
    return fields.find((f) => f.field === name)?.message;
  }
  return undefined;
};

/** Form to create an event, shown in a Drawer. */
function EventForm({ locations, defaultDate, onDone }: { locations: WorkLocation[]; defaultDate: string; onDone: () => void }) {
  const qc = useQueryClient();
  const [name, setName] = useState("");
  const [locationId, setLocationId] = useState("");
  const [startsOn, setStartsOn] = useState(defaultDate);
  const [endsOn, setEndsOn] = useState(defaultDate);
  const [notes, setNotes] = useState("");

  const create = useMutation({
    mutationFn: (body: NewEvent) => post<Event>("/events", body),
    onSuccess: () => {
      qc.invalidateQueries({ queryKey: ["events"] });
      onDone();
    },
  });

  return (
    <form
      className="form"
      onSubmit={(e) => {
        e.preventDefault();
        create.mutate({
          name: name.trim(),
          location_id: locationId || null,
          starts_on: startsOn,
          ends_on: endsOn,
          notes: notes.trim() === "" ? null : notes.trim(),
        });
      }}
    >
      <ErrorBanner error={create.error} />
      <Field label="Name" error={fieldError(create.error, "name")}>
        <input value={name} onChange={(e) => setName(e.target.value)} required />
      </Field>
      <div className="row">
        <Field label="Location (optional)" error={fieldError(create.error, "location_id")}>
          <select value={locationId} onChange={(e) => setLocationId(e.target.value)}>
            <option value="">No location</option>
            {locations.map((l) => (
              <option key={l.id} value={l.id}>
                {l.name}
              </option>
            ))}
          </select>
        </Field>
        <Field label="Starts on" error={fieldError(create.error, "starts_on")}>
          <input type="date" value={startsOn} onChange={(e) => setStartsOn(e.target.value)} required />
        </Field>
        <Field label="Ends on" error={fieldError(create.error, "ends_on")}>
          <input type="date" value={endsOn} onChange={(e) => setEndsOn(e.target.value)} required />
        </Field>
      </div>
      <Field label="Notes" error={fieldError(create.error, "notes")}>
        <textarea value={notes} onChange={(e) => setNotes(e.target.value)} rows={2} />
      </Field>
      <div className="form-actions">
        <button type="submit" disabled={create.isPending}>
          {create.isPending ? "Saving…" : "Create event"}
        </button>
        <Button variant="secondary" onClick={onDone}>
          Cancel
        </Button>
      </div>
    </form>
  );
}

export function SchedulePage() {
  const qc = useQueryClient();
  const [weekStart, setWeekStart] = useState(() => startOfWeek(todayYmd()));
  const [locationId, setLocationId] = useState("");
  const [roleId, setRoleId] = useState("");
  const [selected, setSelected] = useState<Set<Uuid>>(() => new Set());
  const [openForm, setOpenForm] = useState<"shift" | "event" | null>(null);

  const days = useMemo(() => Array.from({ length: 7 }, (_, i) => addDays(weekStart, i)), [weekStart]);
  const from = days[0];
  const to = days[6];

  const me = useQuery({ queryKey: ["me"], queryFn: () => get<AccountUser>("/me") });
  const canWrite = canWriteSchedule(me.data);
  const locations = useQuery({ queryKey: ["work-locations"], queryFn: () => get<WorkLocation[]>("/work-locations") });
  const roles = useQuery({ queryKey: ["job-roles"], queryFn: () => get<JobRole[]>("/job-roles") });

  const shiftParams = new URLSearchParams({ from, to });
  if (locationId) shiftParams.set("location_id", locationId);
  if (roleId) shiftParams.set("role_id", roleId);

  const events = useQuery({
    queryKey: ["events", from, to],
    queryFn: () => get<Event[]>(`/events?from=${from}&to=${to}`),
  });
  const shifts = useQuery({
    queryKey: ["shifts", from, to, locationId, roleId],
    queryFn: () => get<ShiftView[]>(`/shifts?${shiftParams.toString()}`),
  });

  const publish = useMutation({
    mutationFn: (ids: Uuid[]) => post<Shift[]>("/shifts/publish", { ids }),
    onSuccess: () => {
      setSelected(new Set());
      qc.invalidateQueries({ queryKey: ["shifts"] });
    },
  });

  const tzOf = (id: Uuid) => locations.data?.find((l) => l.id === id)?.time_zone ?? "UTC";
  const locationName = (id: Uuid) => locations.data?.find((l) => l.id === id)?.name ?? "";
  const roleName = (id: Uuid) => roles.data?.find((r) => r.id === id)?.name ?? "Role";

  const eventsOn = (day: string) =>
    (events.data ?? []).filter(
      (e) => e.starts_on <= day && day <= e.ends_on && (!locationId || e.location_id === locationId),
    );
  const shiftsOn = (day: string) =>
    (shifts.data ?? [])
      .filter((s) => dateInZone(s.starts_at, tzOf(s.location_id)) === day)
      .sort((a, b) => a.starts_at.localeCompare(b.starts_at));

  const toggle = (id: Uuid) =>
    setSelected((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });

  const draftIds = (shifts.data ?? []).filter((s) => s.status === "draft").map((s) => s.id);
  const selectedDrafts = [...selected].filter((id) => draftIds.includes(id));

  const weekLabel = `${showDay(from, { month: "short", day: "numeric" })} – ${showDay(to, { month: "short", day: "numeric", year: "numeric" })}`;

  return (
    <>
      <PageHeader
        title="Schedule"
        description="Events and shifts for the week."
        action={
          canWrite && (
            <>
              <Button variant="secondary" icon={CalendarPlus} onClick={() => setOpenForm("event")}>
                New event
              </Button>
              <Button icon={Plus} onClick={() => setOpenForm("shift")}>
                New shift
              </Button>
            </>
          )
        }
      />
      <FilterBar>
        <div className="inline">
          <Button variant="secondary" size="sm" icon={ChevronLeft} aria-label="Previous week" onClick={() => setWeekStart(addDays(weekStart, -7))} />
          <Button variant="secondary" size="sm" onClick={() => setWeekStart(startOfWeek(todayYmd()))}>
            Today
          </Button>
          <Button variant="secondary" size="sm" icon={ChevronRight} aria-label="Next week" onClick={() => setWeekStart(addDays(weekStart, 7))} />
          <strong>{weekLabel}</strong>
        </div>
        <Field label="Location">
          <select value={locationId} onChange={(e) => setLocationId(e.target.value)}>
            <option value="">All locations</option>
            {(locations.data ?? []).map((l) => (
              <option key={l.id} value={l.id}>
                {l.name}
              </option>
            ))}
          </select>
        </Field>
        <Field label="Role">
          <select value={roleId} onChange={(e) => setRoleId(e.target.value)}>
            <option value="">All roles</option>
            {(roles.data ?? []).map((r) => (
              <option key={r.id} value={r.id}>
                {r.name}
              </option>
            ))}
          </select>
        </Field>
        {canWrite && selectedDrafts.length > 0 && (
          <>
            <span className="spacer" />
            <button onClick={() => publish.mutate(selectedDrafts)} disabled={publish.isPending}>
              Publish selected ({selectedDrafts.length})
            </button>
          </>
        )}
      </FilterBar>

      <ErrorBanner error={me.error ?? locations.error ?? roles.error ?? events.error ?? shifts.error ?? publish.error} />

      <Drawer open={openForm === "event" && canWrite} onClose={() => setOpenForm(null)} title="New event">
        <EventForm locations={locations.data ?? []} defaultDate={from} onDone={() => setOpenForm(null)} />
      </Drawer>
      <Drawer open={openForm === "shift" && canWrite} onClose={() => setOpenForm(null)} title="New shift" wide>
        <ShiftForm
          locations={locations.data ?? []}
          roles={roles.data ?? []}
          events={events.data ?? []}
          defaults={{ location_id: locationId || undefined, date: from }}
          onSaved={() => setOpenForm(null)}
          onCancel={() => setOpenForm(null)}
        />
      </Drawer>

      <div className="week">
        {days.map((day) => (
          <section key={day} className="week-day">
            <h2>{showDay(day, { weekday: "short", month: "short", day: "numeric" })}</h2>
            {eventsOn(day).map((e) => (
              <Link key={e.id} to={`/events/${e.id}`} className={`chip event ${e.status}`}>
                {e.name}
              </Link>
            ))}
            {shiftsOn(day).map((s) => (
              <div key={s.id} className={`shift ${s.status}`}>
                {canWrite && s.status === "draft" && (
                  <input
                    type="checkbox"
                    aria-label={`Select ${roleName(s.role_id)} shift`}
                    checked={selected.has(s.id)}
                    onChange={() => toggle(s.id)}
                  />
                )}
                <div>
                  <strong>{roleName(s.role_id)}</strong>{" "}
                  <small className="muted">{locationName(s.location_id)}</small>
                  <div>{rangeInZone(s.starts_at, s.ends_at, tzOf(s.location_id))}</div>
                  <small className="muted">
                    {s.assigned.length}/{s.headcount} filled · {shiftNetHours(s)} net
                  </small>{" "}
                  <StatusBadge status={s.status} />
                  {s.event_id && (
                    <div>
                      <Link to={`/events/${s.event_id}`}>Event</Link>
                    </div>
                  )}
                </div>
              </div>
            ))}
          </section>
        ))}
      </div>
    </>
  );
}
