/** Event detail (WP-311): event fields with edit and cancel, its shifts with assigned workers, assign and
 * unassign, and offers of a shift to contractors. Assign shows conflict warnings in yellow and errors in red. */
import { useState, type ReactNode } from "react";
import { useParams } from "react-router-dom";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, get, post, patch } from "../lib/api";
import type {
  AccountUser,
  AssignResult,
  Assignment,
  ConflictWarning,
  Event,
  JobRole,
  OfferInput,
  ShiftView,
  UpdateEvent,
  Uuid,
  Worker,
  WorkLocation,
} from "../lib/types";
import { Pencil, Plus } from "lucide-react";
import { Alert, Button, DescriptionList, Drawer, EmptyState, ErrorBanner, Field, PageHeader, Section, StatusBadge, humanize } from "../components/ui";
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
      className="form"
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
      <div className="form-actions">
        <button type="submit" disabled={save.isPending}>
          {save.isPending ? "Saving…" : "Save event"}
        </button>
        <Button variant="secondary" onClick={onDone}>
          Cancel
        </Button>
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
          <StatusBadge status={shift.status} />
          {shift.pay_override && (
            <small className="muted">
              {" "}
              Pay {money(shift.pay_override.amount)} {humanize(shift.pay_override.basis).toLowerCase()}
            </small>
          )}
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
              <Alert tone="warning" title="Conflicts for this assignment">
                <ul>
                  {warnings.map((w, i) => (
                    <li key={i}>
                      {w.message} <small className="muted">({w.severity})</small>
                    </li>
                  ))}
                </ul>
              </Alert>
            )}
            {feedback && (
              <Alert tone={feedback.tone === "error" ? "danger" : "success"}>{feedback.text}</Alert>
            )}
            {offering && (
              <div className="row actions mt-2">
                <Field label="Contractors (select several)">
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
                </Field>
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
        back={{ to: "/schedule", label: "Schedule" }}
        action={
          canWrite &&
          ev &&
          isOpen && (
            <>
              <Button variant="secondary" icon={Pencil} onClick={() => setEditing(true)}>
                Edit
              </Button>
              <Button
                variant="danger"
                disabled={cancel.isPending}
                onClick={() => {
                  if (window.confirm("Cancel this event?")) cancel.mutate();
                }}
              >
                Cancel event
              </Button>
            </>
          )
        }
      />
      <ErrorBanner error={me.error ?? event.error ?? shifts.error ?? cancel.error} />

      {ev && (
        <Section>
          <DescriptionList
            layout="grid"
            items={[
              ["Status", <StatusBadge status={ev.status} />],
              ["Dates", `${ev.starts_on} to ${ev.ends_on}`],
              ["Location", locationName(ev.location_id)],
              ...(ev.notes ? [["Notes", <span className="pre-wrap">{ev.notes}</span>] as [string, ReactNode]] : []),
            ]}
          />
        </Section>
      )}

      <Drawer open={editing && !!ev} onClose={() => setEditing(false)} title="Edit event">
        {ev && <EventEditForm event={ev} locations={locations.data ?? []} onDone={() => setEditing(false)} />}
      </Drawer>

      <Drawer open={addingShift && !!ev} onClose={() => setAddingShift(false)} title="Add shift" wide>
        {ev && (
          <ShiftForm
            locations={locations.data ?? []}
            roles={roles.data ?? []}
            events={[ev]}
            defaults={{ event_id: ev.id, location_id: ev.location_id ?? undefined, date: ev.starts_on }}
            onSaved={() => setAddingShift(false)}
            onCancel={() => setAddingShift(false)}
          />
        )}
      </Drawer>

      <Section
        title="Shifts"
        action={
          canWrite &&
          isOpen &&
          ev && (
            <Button variant="secondary" size="sm" icon={Plus} onClick={() => setAddingShift(true)}>
              Add shift
            </Button>
          )
        }
      >
        {workers.error && <Alert tone="warning">Workers could not be loaded, so the worker picker is empty.</Alert>}
        {shifts.data && shifts.data.length === 0 && <EmptyState compact>No shifts for this event yet.</EmptyState>}
        {shifts.data && shifts.data.length > 0 && (
          <div className="table-wrap">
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
          </div>
        )}
      </Section>
    </>
  );
}
