/** Worker page panel (WP-501): feedback notes, one-on-ones and goals with check-ins. Hides itself when the API
 * returns 403. Write controls follow the grants in `FeedbackWrite` (crates/core/src/auth.rs). */
import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ApiError, get, patch, post } from "../lib/api";
import type {
  AccessRole,
  FeedbackActionItem,
  FeedbackNote,
  FeedbackNoteKind,
  FeedbackVisibility,
  Goal,
  GoalCheckIn,
  GoalStatus,
  OneOnOne,
  Worker,
} from "../lib/types";
import { Plus } from "lucide-react";
import { Button, Drawer, ErrorBanner, Field, Section, StatusBadge, Table } from "./ui";
import { errorText, useCurrentUser } from "./TimeOffPanel";

const WRITE_ROLES: AccessRole[] = ["owner", "hr_admin", "manager"];

const NOTE_KIND_LABELS: Record<FeedbackNoteKind, string> = {
  praise: "Praise",
  coaching: "Coaching",
  observation: "Observation",
  contractor_performance: "Contractor performance",
};

const VISIBILITY_LABELS: Record<FeedbackVisibility, string> = {
  private: "Private (author only)",
  shared: "Shared with the worker",
  hr_only: "HR only",
};

const GOAL_STATUS_LABELS: Record<GoalStatus, string> = {
  active: "Active",
  achieved: "Achieved",
  dropped: "Dropped",
};

const isForbidden = (e: unknown) => e instanceof ApiError && e.status === 403;
const day = (iso: string) => new Date(iso).toLocaleDateString();

/** The feedback notes query. The worker page reuses it to hide the Performance tab on 403. */
export const feedbackNotesQuery = (workerId: string) => ({
  queryKey: ["feedback-notes", workerId],
  queryFn: () => get<FeedbackNote[]>(`/workers/${workerId}/feedback`),
});

export function PerformancePanel({ workerId }: { workerId: string }) {
  const qc = useQueryClient();
  const me = useCurrentUser();
  const worker = useQuery({ queryKey: ["worker", workerId], queryFn: () => get<Worker>(`/workers/${workerId}`) });
  const notes = useQuery(feedbackNotesQuery(workerId));
  const meetings = useQuery({
    queryKey: ["one-on-ones", workerId],
    queryFn: () => get<OneOnOne[]>(`/workers/${workerId}/one-on-ones`),
  });
  const goals = useQuery({ queryKey: ["goals", workerId], queryFn: () => get<Goal[]>(`/workers/${workerId}/goals`) });

  // Note form
  const [noteKind, setNoteKind] = useState<FeedbackNoteKind | "">("");
  const [noteVisibility, setNoteVisibility] = useState<FeedbackVisibility>("private");
  const [noteBody, setNoteBody] = useState("");

  // 1:1 form
  const [heldOn, setHeldOn] = useState("");
  const [meetingNotes, setMeetingNotes] = useState("");
  const [meetingShared, setMeetingShared] = useState(false);
  const [nextOn, setNextOn] = useState("");
  const [pendingItems, setPendingItems] = useState<FeedbackActionItem[]>([]);
  const [itemText, setItemText] = useState("");
  const [itemOwner, setItemOwner] = useState<"worker" | "manager">("worker");

  // Goal form and check-in form
  const [goalTitle, setGoalTitle] = useState("");
  const [goalDescription, setGoalDescription] = useState("");
  const [goalDue, setGoalDue] = useState("");
  const [checkInGoal, setCheckInGoal] = useState<string | null>(null);
  const [checkInNote, setCheckInNote] = useState("");
  const [checkInProgress, setCheckInProgress] = useState("");
  // The goal whose check-ins are open below the goals table. Its check-ins load only when opened.
  const [openGoal, setOpenGoal] = useState<string | null>(null);
  // Which create drawer is open.
  const [drawer, setDrawer] = useState<"note" | "meeting" | "goal" | null>(null);

  const refresh = (key: string) => qc.invalidateQueries({ queryKey: [key, workerId] });

  const addNote = useMutation({
    mutationFn: (body: { kind: FeedbackNoteKind; visibility: FeedbackVisibility; body: string }) =>
      post<FeedbackNote>(`/workers/${workerId}/feedback`, body),
    onSuccess: () => {
      setNoteBody("");
      setNoteKind("");
      setDrawer(null);
      refresh("feedback-notes");
    },
  });

  const addMeeting = useMutation({
    mutationFn: (body: { held_on: string; notes: string; shared: boolean; action_items: FeedbackActionItem[]; next_on: string | null }) =>
      post<OneOnOne>(`/workers/${workerId}/one-on-ones`, body),
    onSuccess: () => {
      setHeldOn("");
      setMeetingNotes("");
      setMeetingShared(false);
      setNextOn("");
      setPendingItems([]);
      setDrawer(null);
      refresh("one-on-ones");
    },
  });

  const toggleItem = useMutation({
    mutationFn: (req: { meeting: OneOnOne; items: FeedbackActionItem[] }) =>
      patch<OneOnOne>(`/one-on-ones/${req.meeting.id}`, { action_items: req.items }),
    onSuccess: () => refresh("one-on-ones"),
  });

  const addGoal = useMutation({
    mutationFn: (body: { title: string; description: string | null; due: string | null }) =>
      post<Goal>(`/workers/${workerId}/goals`, body),
    onSuccess: () => {
      setGoalTitle("");
      setGoalDescription("");
      setGoalDue("");
      setDrawer(null);
      refresh("goals");
    },
  });

  const setGoalStatus = useMutation({
    mutationFn: (req: { goal: Goal; status: GoalStatus }) => patch<Goal>(`/goals/${req.goal.id}`, { status: req.status }),
    onSuccess: () => refresh("goals"),
  });

  const checkIn = useMutation({
    mutationFn: (req: { goal: Goal; note: string; progress_percent: number }) =>
      post<GoalCheckIn>(`/goals/${req.goal.id}/check-ins`, { note: req.note, progress_percent: req.progress_percent }),
    onSuccess: (created) => {
      qc.invalidateQueries({ queryKey: ["goal-check-ins", created.goal_id] });
      setOpenGoal(created.goal_id);
      setCheckInGoal(null);
      setCheckInNote("");
      setCheckInProgress("");
    },
  });

  if ([notes, meetings, goals].some((q) => isForbidden(q.error))) return null;

  const canWrite = !!me.data && me.data.roles.some((r) => WRITE_ROLES.includes(r));
  const kindOptions: FeedbackNoteKind[] =
    worker.data?.worker_type === "contractor"
      ? ["contractor_performance"]
      : ["praise", "coaching", "observation"];
  const activeKind = noteKind || kindOptions[0];
  const progress = Number(checkInProgress);
  const progressValid = checkInProgress.trim() !== "" && Number.isInteger(progress) && progress >= 0 && progress <= 100;
  const failure = addNote.error ?? addMeeting.error ?? toggleItem.error ?? addGoal.error ?? setGoalStatus.error ?? checkIn.error;
  const openedGoal = openGoal ? goals.data?.find((g) => g.id === openGoal) : undefined;

  const checkInTarget = checkInGoal ? goals.data?.find((g) => g.id === checkInGoal) : undefined;
  const closeDrawer = () => {
    setDrawer(null);
    addNote.reset();
    addMeeting.reset();
    addGoal.reset();
  };
  const closeCheckIn = () => {
    setCheckInGoal(null);
    checkIn.reset();
  };
  const addButton = (kind: "note" | "meeting" | "goal", label: string) =>
    canWrite && (
      <Button variant="secondary" size="sm" icon={Plus} onClick={() => setDrawer(kind)}>
        {label}
      </Button>
    );

  return (
    <div className="stack">
      <ErrorBanner error={failure ? errorText(failure) : notes.error ?? meetings.error ?? goals.error} />

      <Section title="Feedback notes" action={addButton("note", "Add note")}>
        <Table
          rows={notes.data ?? []}
          empty="No feedback notes yet."
          columns={[
            { header: "Date", cell: (n: FeedbackNote) => day(n.created_at) },
            { header: "Kind", cell: (n: FeedbackNote) => NOTE_KIND_LABELS[n.kind] },
            { header: "Visibility", cell: (n: FeedbackNote) => VISIBILITY_LABELS[n.visibility] },
            { header: "Note", cell: (n: FeedbackNote) => <span className="pre-wrap">{n.body}</span> },
          ]}
        />
      </Section>

      <Section title="One-on-ones" action={addButton("meeting", "Record one-on-one")}>
        <Table
          rows={meetings.data ?? []}
          empty="No one-on-ones recorded."
          columns={[
            { header: "Held on", cell: (m: OneOnOne) => m.held_on },
            { header: "Notes", cell: (m: OneOnOne) => <span className="pre-wrap">{m.notes || "—"}</span> },
            {
              header: "Action items",
              cell: (m: OneOnOne) =>
                m.action_items.length === 0 ? (
                  "—"
                ) : (
                  <ul className="plain">
                    {m.action_items.map((item, i) => (
                      <li key={i}>
                        <label className="field check">
                          <input
                            type="checkbox"
                            checked={item.done}
                            disabled={!canWrite || toggleItem.isPending}
                            onChange={(e) =>
                              toggleItem.mutate({
                                meeting: m,
                                items: m.action_items.map((x, j) => (j === i ? { ...x, done: e.target.checked } : x)),
                              })
                            }
                          />
                          <span>{item.text} <small className="muted">({item.owner}{item.due ? `, due ${item.due}` : ""})</small></span>
                        </label>
                      </li>
                    ))}
                  </ul>
                ),
            },
            { header: "Next", cell: (m: OneOnOne) => m.next_on ?? "—" },
            {
              header: "Shared",
              cell: (m: OneOnOne) => <StatusBadge status={m.shared ? "yes" : "no"} label={m.shared ? "Yes" : "No"} />,
            },
          ]}
        />
      </Section>

      <Section title="Goals" action={addButton("goal", "Add goal")}>
        <Table
          rows={goals.data ?? []}
          empty="No goals set."
          columns={[
            {
              header: "Goal",
              cell: (g: Goal) => (
                <>
                  {g.title}
                  {g.description && <small className="muted"><br />{g.description}</small>}
                </>
              ),
            },
            { header: "Due", cell: (g: Goal) => g.due ?? "—" },
            {
              header: "Status",
              cell: (g: Goal) =>
                canWrite ? (
                  <select
                    value={g.status}
                    disabled={setGoalStatus.isPending}
                    onChange={(e) => setGoalStatus.mutate({ goal: g, status: e.target.value as GoalStatus })}
                  >
                    {(Object.keys(GOAL_STATUS_LABELS) as GoalStatus[]).map((s) => (
                      <option key={s} value={s}>{GOAL_STATUS_LABELS[s]}</option>
                    ))}
                  </select>
                ) : (
                  <StatusBadge status={g.status} label={GOAL_STATUS_LABELS[g.status]} />
                ),
            },
            {
              header: "",
              cell: (g: Goal) => (
                <div className="row-actions">
                  <button className="link" onClick={() => setOpenGoal(openGoal === g.id ? null : g.id)}>
                    {openGoal === g.id ? "Hide check-ins" : "Show check-ins"}
                  </button>
                  {canWrite && (
                    <button className="link" onClick={() => setCheckInGoal(checkInGoal === g.id ? null : g.id)}>Check in</button>
                  )}
                </div>
              ),
            },
          ]}
        />
        {openedGoal && <GoalCheckIns goal={openedGoal} />}
      </Section>

      {canWrite && (
        <>
          <Drawer open={drawer === "note"} onClose={closeDrawer} title="Add feedback note">
            <form
              className="form"
              onSubmit={(e) => {
                e.preventDefault();
                if (noteBody.trim() === "") return;
                addNote.mutate({ kind: activeKind, visibility: noteVisibility, body: noteBody.trim() });
              }}
            >
              <ErrorBanner error={addNote.error ? errorText(addNote.error) : null} />
              <div className="row">
                <Field label="Kind">
                  <select value={activeKind} onChange={(e) => setNoteKind(e.target.value as FeedbackNoteKind)}>
                    {kindOptions.map((k) => <option key={k} value={k}>{NOTE_KIND_LABELS[k]}</option>)}
                  </select>
                </Field>
                <Field label="Visibility">
                  <select value={noteVisibility} onChange={(e) => setNoteVisibility(e.target.value as FeedbackVisibility)}>
                    <option value="private">{VISIBILITY_LABELS.private}</option>
                    <option value="shared">{VISIBILITY_LABELS.shared}</option>
                  </select>
                </Field>
              </div>
              <Field label="Note">
                <textarea rows={4} value={noteBody} onChange={(e) => setNoteBody(e.target.value)} />
              </Field>
              <div className="form-actions">
                <button type="submit" disabled={addNote.isPending || noteBody.trim() === ""}>Add note</button>
                <Button variant="secondary" onClick={closeDrawer}>Cancel</Button>
              </div>
            </form>
          </Drawer>

          <Drawer open={drawer === "meeting"} onClose={closeDrawer} title="Record one-on-one" wide>
            <form
              className="form"
              onSubmit={(e) => {
                e.preventDefault();
                if (heldOn === "") return;
                addMeeting.mutate({
                  held_on: heldOn,
                  notes: meetingNotes,
                  shared: meetingShared,
                  action_items: pendingItems,
                  next_on: nextOn === "" ? null : nextOn,
                });
              }}
            >
              <ErrorBanner error={addMeeting.error ? errorText(addMeeting.error) : null} />
              <div className="row">
                <Field label="Held on">
                  <input type="date" value={heldOn} onChange={(e) => setHeldOn(e.target.value)} />
                </Field>
                <Field label="Next meeting">
                  <input type="date" value={nextOn} onChange={(e) => setNextOn(e.target.value)} />
                </Field>
              </div>
              <Field label="Agenda and notes">
                <textarea rows={4} value={meetingNotes} onChange={(e) => setMeetingNotes(e.target.value)} />
              </Field>
              <label className="field check">
                <input type="checkbox" checked={meetingShared} onChange={(e) => setMeetingShared(e.target.checked)} />
                <span>Share the notes with the worker</span>
              </label>
              <fieldset className="checks">
                <legend>Action items</legend>
                {pendingItems.length > 0 && (
                  <ul className="plain">
                    {pendingItems.map((item, i) => (
                      <li key={i}>
                        {item.text} <small className="muted">({item.owner})</small>{" "}
                        <button type="button" className="link" onClick={() => setPendingItems((p) => p.filter((_, j) => j !== i))}>Remove</button>
                      </li>
                    ))}
                  </ul>
                )}
                <div className="row">
                  <input placeholder="Action item" aria-label="Action item" value={itemText} onChange={(e) => setItemText(e.target.value)} />
                  <select aria-label="Owner" value={itemOwner} onChange={(e) => setItemOwner(e.target.value as "worker" | "manager")}>
                    <option value="worker">Worker</option>
                    <option value="manager">Manager</option>
                  </select>
                  <Button
                    variant="secondary"
                    icon={Plus}
                    disabled={itemText.trim() === ""}
                    onClick={() => {
                      setPendingItems((p) => [...p, { text: itemText.trim(), owner: itemOwner, due: null, done: false }]);
                      setItemText("");
                    }}
                  >
                    Add item
                  </Button>
                </div>
              </fieldset>
              <div className="form-actions">
                <button type="submit" disabled={addMeeting.isPending || heldOn === ""}>Record one-on-one</button>
                <Button variant="secondary" onClick={closeDrawer}>Cancel</Button>
              </div>
            </form>
          </Drawer>

          <Drawer open={drawer === "goal"} onClose={closeDrawer} title="Add goal">
            <form
              className="form"
              onSubmit={(e) => {
                e.preventDefault();
                if (goalTitle.trim() === "") return;
                addGoal.mutate({
                  title: goalTitle.trim(),
                  description: goalDescription.trim() === "" ? null : goalDescription.trim(),
                  due: goalDue === "" ? null : goalDue,
                });
              }}
            >
              <ErrorBanner error={addGoal.error ? errorText(addGoal.error) : null} />
              <div className="row">
                <Field label="Goal">
                  <input value={goalTitle} onChange={(e) => setGoalTitle(e.target.value)} />
                </Field>
                <Field label="Due">
                  <input type="date" value={goalDue} onChange={(e) => setGoalDue(e.target.value)} />
                </Field>
              </div>
              <Field label="Description">
                <input value={goalDescription} onChange={(e) => setGoalDescription(e.target.value)} />
              </Field>
              <div className="form-actions">
                <button type="submit" disabled={addGoal.isPending || goalTitle.trim() === ""}>Add goal</button>
                <Button variant="secondary" onClick={closeDrawer}>Cancel</Button>
              </div>
            </form>
          </Drawer>

          <Drawer open={!!checkInTarget} onClose={closeCheckIn} title={checkInTarget ? `Check in: ${checkInTarget.title}` : "Check in"}>
            <form
              className="form"
              onSubmit={(e) => {
                e.preventDefault();
                const goal = goals.data?.find((g) => g.id === checkInGoal);
                if (!goal || !progressValid || checkInNote.trim() === "") return;
                checkIn.mutate({ goal, note: checkInNote.trim(), progress_percent: progress });
              }}
            >
              <ErrorBanner error={checkIn.error ? errorText(checkIn.error) : null} />
              <div className="row">
                <Field label="Progress (%)">
                  <input type="number" min={0} max={100} value={checkInProgress} onChange={(e) => setCheckInProgress(e.target.value)} />
                </Field>
                <Field label="Check-in note">
                  <input value={checkInNote} onChange={(e) => setCheckInNote(e.target.value)} />
                </Field>
              </div>
              <div className="form-actions">
                <button type="submit" disabled={checkIn.isPending || !progressValid || checkInNote.trim() === ""}>Save check-in</button>
                <Button variant="secondary" onClick={closeCheckIn}>Cancel</Button>
              </div>
            </form>
          </Drawer>
        </>
      )}
    </div>
  );
}

/** Every check-in on one goal, oldest first (GET /goals/{id}/check-ins). Mounted only while the goal is open. */
function GoalCheckIns({ goal }: { goal: Goal }) {
  const checkIns = useQuery({
    queryKey: ["goal-check-ins", goal.id],
    queryFn: () => get<GoalCheckIn[]>(`/goals/${goal.id}/check-ins`),
  });
  return (
    <div className="mt-4">
      <h3>Check-ins: {goal.title}</h3>
      <ErrorBanner error={checkIns.error} />
      <Table
        rows={checkIns.data ?? []}
        empty="No check-ins yet."
        columns={[
          { header: "When", cell: (c: GoalCheckIn) => new Date(c.at).toLocaleString() },
          { header: "Progress", cell: (c: GoalCheckIn) => `${c.progress_percent}%` },
          { header: "Note", cell: (c: GoalCheckIn) => <span className="pre-wrap">{c.note}</span> },
        ]}
      />
    </div>
  );
}
