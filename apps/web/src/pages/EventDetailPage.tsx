/** Event detail (WP-311): event fields with edit and cancel, its shifts with assigned workers, assign and
 * unassign, and offers of a shift to contractors. Assign shows conflict warnings in yellow and errors in red. */
import { useState } from "react";
import { Link, useParams } from "react-router-dom";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, get, post, patch } from "../lib/api";
import type {
  AccountUser,
  AssignResult,
  Assignment,
  ConflictWarning,
  Event,
  EventStatus,
  JobRole,
  OfferInput,
  ShiftView,
  UpdateEvent,
  Uuid,
  Worker,
  WorkLocation,
} from "../lib/types";
import { ErrorBanner, Field, PageHeader } from "../components/ui";
import {
  ShiftForm,
  canWriteSchedule,
  errorMessage,
  money,
  rangeInZone,
  shiftNetHours,
} from "../components/ShiftForm";
import { workerName } from "./WorkersPage";

/** Per-shift feedback shown under a shift row. */
type Feedback = { tone: "ok" | "error"; text: string };

function EventEditForm({
  event,
  locations,
  onDone,
}: {
  event: Event;
  locations: WorkLocation[];
  onDone: () => void;
}) {
  const qc = useQueryClient();
  const [name, setName] = useState(event.name);
  const [locationId, setLocationId] = useState(event.location_id ?? "");
  const [startsOn, setStartsOn] = useState(event.starts_on);
  const [endsOn, setEndsOn] = useState(event.ends_on);
  const [notes, setNotes] = useState(event.notes ?? "");
  const [status, setStatus] = useState<"draft" | "confirmed">(event.status === "confirmed" ? "confirmed" : "draft");

  const save = useMutation({
    mutationFn: (body: UpdateEvent) => patch<Event>(`/events/${event.id}`, body),
    onSuccess: () => {
      qc.invalidateQueries({ queryKey: ["event", event.id] });
      qc.invalidateQueries({ queryKey: ["events"] });
      onDone();
    },
  });

  const fieldErr = (name: string) =>
    save.error && "fields" in save.error
      ? (save.error as { fields: { field: string; message: string }[] }).fields.find((f) => f.field === name)?.message
      : undefined;

  return (
    <form
      className="card form"
      onSubmit={(e) => {
        e.preventDefault();
        save.mutate({
          name: name.trim(),
          location_id: locationId || null,
          starts_on: startsOn,
          ends_on: endsOn,
          notes: notes.trim() === "" ? null : notes.trim(),
          status,
        });
      }}
    >
      <h2>Edit event</h2>
      <ErrorBanner error={save.error} />
      <Field label="Name" error={fieldErr("name")}>
        <input value={name} onChange={(e) => setName(e.target.value)} required />
      </Field>
      <div className="row">
        <Field label="Location" error={fieldErr("location_id")}>
          <select value={locationId} onChange={(e) => setLocationId(e.target.value)}>
            <option value="">No location</option>
            {locations.map((l) => (
              <option key={l.id} value={l.id}>
                {l.name}
              </option>
            ))}
          </select>
        </Field>
        <Field label="Starts on" error={fieldErr("starts_on")}>
          <input type="date" value={startsOn} onChange={(e) => setStartsOn(e.target.value)} required />
        </Field>
        <Field label="Ends on" error={fieldErr("ends_on")}>
          <input type="date" value={endsOn} onChange={(e) => setEndsOn(e.target.value)} required />
        </Field>
        <Field label="Status">
          <select value={status} onChange={(e) => setStatus(e.target.value as "draft" | "confirmed")}>
            <option value="draft">Draft</option>
            <option value="confirmed">Confirmed</option>
          </select>
        </Field>
      </div>
      <Field label="Notes" error={fieldErr("notes")}>
        <textarea value={notes} onChange={(e) => setNotes(e.target.value)} rows={2} />
      </Field>
      <div className="row actions">
        <button type="submit" disabled={save.isPending}>
          {save.isPending ? "Saving…" : "Save event"}
        </button>
        <button type="button" className="link" onClick={onDone}>
          Cancel
        </button>
      </div>
    </form>
  );
}

/** One shift with its assigned workers, an assign picker and a contractor offer panel. */
function ShiftRow({
  shift,
  tz,
  roleName,
  locationName,
  workers,
  canWrite,
}: {
  shift: ShiftView;
  tz: string;
  roleName: string;
  locationName: string;
  workers: Worker[];
  canWrite: boolean;
}) {
  const qc = useQueryClient();
  const [workerId, setWorkerId] = useState<Uuid>("");
  const [warnings, setWarnings] = useState<ConflictWarning[]>([]);
  const [feedback, setFeedback] = useState<Feedback | null>(null);
  const [offering, setOffering] = useState(false);
  const [offerIds, setOfferIds] = useState<Uuid[]>([]);

  const nameOf = (id: Uuid) => {
    const w = workers.find((x) => x.id === id);
    return w ? workerName(w) : "Worker";
  };
  const refresh = () => {
    qc.invalidateQueries({ queryKey: ["event-shifts"] });
    qc.invalidateQueries({ queryKey: ["shifts"] });
  };

  const assign = useMutation({
    mutationFn: (id: Uuid) => post<AssignResult>(`/shifts/${shift.id}/assign`, { worker_id: id }),
    onMutate: () => {
      setWarnings([]);
      setFeedback(null);
    },
    onSuccess: (res) => {
      setWarnings(res.warnings);
      setWorkerId("");
      refresh();
    },
    onError: (e) => setFeedback({ tone: "error", text: errorMessage(e) }),
  });

  const unassign = useMutation({
    mutationFn: (id: Uuid) => post<Assignment>(`/shifts/${shift.id}/unassign`, { worker_id: id }),
    onMutate: () => {
      setWarnings([]);
      setFeedback(null);
    },
    onSuccess: refresh,
    onError: (e) => setFeedback({ tone: "error", text: errorMessage(e) }),
  });

  const offer = useMutation({
    mutationFn: (ids: Uuid[]) => {
      const body: OfferInput = { worker_ids: ids };
      return post<Assignment[]>(`/shifts/${shift.id}/offer`, body);
    },
    onMutate: () => setFeedback(null),
    onSuccess: (rows) => {
      setOffering(false);
      setOfferIds([]);
      setFeedback({ tone: "ok", text: `Offered to ${rows.length} contractor${rows.length === 1 ? "" : "s"}.` });
      refresh();
    },
    onError: (e) => setFeedback({ tone: "error", text: errorMessage(e) }),
  });

  const assignedIds = new Set(shift.assigned.map((a) => a.worker_id));
  const assignable = workers.filter((w) => w.status === "active" && !assignedIds.has(w.id));
  const contractors = workers.filter((w) => w.status === "active" && w.worker_type === "contractor" && !assignedIds.has(w.id));
  const open = shift.status !== "cancelled";

  return (
    <>
      <tr>
        <td>
          {rangeInZone(shift.starts_at, shift.ends_at, tz)}
          <br />
          <small className="muted">{shiftNetHours(shift)} net</small>
        </td>
        <td>
          {roleName}
          <br />
          <small className="muted">{locationName}</small>
        </td>
        <td>
          {shift.assigned.length}/{shift.headcount} filled
          <br />
          <small className="muted">
            {shift.status}
            {shift.pay_override ? ` · pay ${money(shift.pay_override.amount)} ${shift.pay_override.basis.replace(/_/g, " ")}` : ""}
          </small>
        </td>
        <td>
          {shift.assigned.length === 0 && <span className="muted">None</span>}
          <ul className="plain">
            {shift.assigned.map((a) => (
              <li key={a.id}>
                {nameOf(a.worker_id)}
                {canWrite && open && (
                  <>
                    {" "}
                    <button className="link" onClick={() => unassign.mutate(a.worker_id)} disabled={unassign.isPending}>
                      Unassign
                    </button>
                  </>
                )}
              </li>
            ))}
          </ul>
        </td>
        <td>
          {canWrite && open && (
            <div className="row-actions">
              <select value={workerId} onChange={(e) => setWorkerId(e.target.value)} aria-label="Worker to assign">
                <option value="">Choose worker</option>
                {assignable.map((w) => (
                  <option key={w.id} value={w.id}>
                    {workerName(w)}
                  </option>
                ))}
              </select>
              <button onClick={() => workerId && assign.mutate(workerId)} disabled={!workerId || assign.isPending}>
                Assign
              </button>
              <button className="link" onClick={() => setOffering(!offering)}>
                Offer to contractors
              </button>
            </div>
          )}
        </td>
      </tr>
      {(warnings.length > 0 || feedback || offering) && (
        <tr>
          <td colSpan={5}>
            {warnings.length > 0 && (
              <div className="banner warning" role="status">
                <strong>Conflicts for this assignment</strong>
                <ul>
                  {warnings.map((w, i) => (
                    <li key={i}>
                      {w.message} <small className="muted">({w.severity})</small>
                    </li>
                  ))}
                </ul>
              </div>
            )}
            {feedback && (
              <div className={feedback.tone === "error" ? "banner error" : "banner ok"} role="alert">
                {feedback.text}
              </div>
            )}
            {offering && (
              <div className="row actions">
                <label className="field">
                  <span>Contractors (select several)</span>
                  <select
                    multiple
                    size={Math.min(6, Math.max(2, contractors.length))}
                    value={offerIds}
                    onChange={(e) => setOfferIds(Array.from(e.target.selectedOptions, (o) => o.value))}
                  >
                    {contractors.map((w) => (
                      <option key={w.id} value={w.id}>
                        {workerName(w)}
                      </option>
                    ))}
                  </select>
                </label>
                <button onClick={() => offer.mutate(offerIds)} disabled={offerIds.length === 0 || offer.isPending}>
                  Send offers
                </button>
              </div>
            )}
          </td>
        </tr>
      )}
    </>
  );
}

export function EventDetailPage() {
  const { id = "" } = useParams();
  const [editing, setEditing] = useState(false);
  const [addingShift, setAddingShift] = useState(false);

  const me = useQuery({ queryKey: ["me"], queryFn: () => get<AccountUser>("/me") });
  const canWrite = canWriteSchedule(me.data);
  const event = useQuery({ queryKey: ["event", id], queryFn: () => get<Event>(`/events/${id}`), enabled: id !== "" });
  const shifts = useQuery({
    queryKey: ["event-shifts", id],
    queryFn: () => get<ShiftView[]>(`/shifts?event_id=${id}`),
    enabled: id !== "",
  });
  const locations = useQuery({ queryKey: ["work-locations"], queryFn: () => get<WorkLocation[]>("/work-locations") });
  const roles = useQuery({ queryKey: ["job-roles"], queryFn: () => get<JobRole[]>("/job-roles") });
  const workers = useQuery({ queryKey: ["workers"], queryFn: () => get<Worker[]>("/workers") });

  const qc = useQueryClient();
  const cancel = useMutation({
    mutationFn: () => api<Event>("POST", `/events/${id}/cancel`),
    onSuccess: () => {
      qc.invalidateQueries({ queryKey: ["event", id] });
      qc.invalidateQueries({ queryKey: ["events"] });
      qc.invalidateQueries({ queryKey: ["event-shifts", id] });
    },
  });

  const ev = event.data;
  const tzOf = (locId: Uuid) => locations.data?.find((l) => l.id === locId)?.time_zone ?? "UTC";
  const locationName = (locId: Uuid | null) => locations.data?.find((l) => l.id === locId)?.name ?? "No location";
  const roleName = (roleId: Uuid) => roles.data?.find((r) => r.id === roleId)?.name ?? "Role";
  const isOpen = ev !== undefined && ev.status !== "cancelled";

  return (
    <>
      <PageHeader
        title={ev ? ev.name : "Event"}
        action={
          canWrite &&
          ev &&
          isOpen && (
            <div className="row actions">
              <button className="link" onClick={() => setEditing(!editing)}>
                {editing ? "Close edit" : "Edit"}
              </button>
              <button
                className="link"
                disabled={cancel.isPending}
                onClick={() => {
                  if (window.confirm("Cancel this event?")) cancel.mutate();
                }}
              >
                Cancel event
              </button>
            </div>
          )
        }
      />
      <p>
        <Link to="/schedule">← Back to schedule</Link>
      </p>
      <ErrorBanner error={me.error ?? event.error ?? shifts.error ?? cancel.error} />

      {ev && (
        <section className="card">
          <dl className="facts">
            <dt>Status</dt>
            <dd>{statusLabel(ev.status)}</dd>
            <dt>Dates</dt>
            <dd>
              {ev.starts_on} to {ev.ends_on}
            </dd>
            <dt>Location</dt>
            <dd>{locationName(ev.location_id)}</dd>
            {ev.notes && (
              <>
                <dt>Notes</dt>
                <dd>{ev.notes}</dd>
              </>
            )}
          </dl>
        </section>
      )}

      {editing && ev && (
        <EventEditForm event={ev} locations={locations.data ?? []} onDone={() => setEditing(false)} />
      )}

      <section className="card">
        <div className="page-header">
          <h2>Shifts</h2>
          {canWrite && isOpen && ev && (
            <button className="link" onClick={() => setAddingShift(!addingShift)}>
              {addingShift ? "Close" : "Add shift"}
            </button>
          )}
        </div>
        {addingShift && ev && (
          <ShiftForm
            locations={locations.data ?? []}
            roles={roles.data ?? []}
            events={[ev]}
            defaults={{ event_id: ev.id, location_id: ev.location_id ?? undefined, date: ev.starts_on }}
            onSaved={() => setAddingShift(false)}
            onCancel={() => setAddingShift(false)}
          />
        )}
        {shifts.data && shifts.data.length === 0 && <p className="muted">No shifts for this event yet.</p>}
        {shifts.data && shifts.data.length > 0 && (
          <table>
            <thead>
              <tr>
                <th>When</th>
                <th>Role</th>
                <th>Fill</th>
                <th>Assigned</th>
                <th>Actions</th>
              </tr>
            </thead>
            <tbody>
              {shifts.data.map((s) => (
                <ShiftRow
                  key={s.id}
                  shift={s}
                  tz={tzOf(s.location_id)}
                  roleName={roleName(s.role_id)}
                  locationName={locationName(s.location_id)}
                  workers={workers.data ?? []}
                  canWrite={canWrite}
                />
              ))}
            </tbody>
          </table>
        )}
        {workers.error && <p className="muted">Workers could not be loaded, so the worker picker is empty.</p>}
      </section>
    </>
  );
}

const statusLabel = (s: EventStatus) => s.charAt(0).toUpperCase() + s.slice(1);
