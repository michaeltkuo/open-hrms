/** My growth: shared feedback, shared one-on-ones, my goals and check-ins, and my corrective actions. Built by WP-513. */
import { useState, type FormEvent } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { get, post, ApiError } from "../lib/api";
import type {
  AcknowledgeCorrectiveAction,
  AcknowledgedCorrectiveAction,
  CorrectiveAction,
  CorrectiveLevel,
  FeedbackGoal,
  FeedbackGoalCheckIn,
  FeedbackMine,
  FeedbackNoteKind,
  FeedbackOneOnOne,
} from "../lib/types";
import { ErrorBanner, Field, PageHeader } from "../components/ui";

/** Same wording as the server's e-signature consent (crates/core/src/signatures.rs CONSENT_TEXT). */
const ESIGN_CONSENT =
  "I agree to sign this document electronically. My typed name is my signature and has the same effect as a handwritten signature.";

const NOTE_KIND: Record<FeedbackNoteKind, string> = {
  praise: "Praise",
  coaching: "Coaching",
  observation: "Observation",
  contractor_performance: "Performance",
};

const LEVEL: Record<CorrectiveLevel, string> = {
  verbal_warning: "Verbal warning",
  written_warning: "Written warning",
  final_warning: "Final warning",
  pip: "Performance improvement plan",
};

const GOAL_STATUS: Record<FeedbackGoal["status"], string> = {
  active: "Active",
  achieved: "Achieved",
  dropped: "Dropped",
};

/** Dates arrive as "YYYY-MM-DD" (no time zone); parse them as local dates. */
function formatDay(iso: string | null | undefined): string {
  if (!iso) return "";
  const d = new Date(iso.length === 10 ? `${iso}T00:00:00` : iso);
  return d.toLocaleDateString("en-US", { year: "numeric", month: "short", day: "numeric" });
}

export function MyGrowthPage() {
  const feedback = useQuery({ queryKey: ["my-feedback"], queryFn: () => get<FeedbackMine>("/me/feedback") });
  const actions = useQuery({
    queryKey: ["my-corrective-actions"],
    queryFn: () => get<CorrectiveAction[]>("/me/corrective-actions"),
  });

  const notes = feedback.data?.notes ?? [];
  const oneOnOnes = feedback.data?.one_on_ones ?? [];
  const goals = feedback.data?.goals ?? [];
  const issuedActions = actions.data ?? [];

  return (
    <div className="worker-portal">
      <PageHeader title="My growth" />
      <ErrorBanner error={feedback.error} />
      <ErrorBanner error={actions.error} />

      <section className="card portal-task">
        <h2>Shared feedback</h2>
        {feedback.isPending && <p className="muted">Loading feedback…</p>}
        {feedback.data && notes.length === 0 && <p className="muted">No feedback has been shared with you yet.</p>}
        {notes.length > 0 && (
          <ul className="comment-list">
            {notes.map((n) => (
              <li key={n.id}>
                <strong>{NOTE_KIND[n.kind]}</strong> <span className="muted">{formatDay(n.created_at)}</span>
                <p>{n.body}</p>
              </li>
            ))}
          </ul>
        )}
      </section>

      <section className="card portal-task">
        <h2>Shared one-on-ones</h2>
        {feedback.data && oneOnOnes.length === 0 && <p className="muted">No one-on-ones have been shared with you.</p>}
        {oneOnOnes.map((m) => (
          <OneOnOneCard key={m.id} meeting={m} />
        ))}
      </section>

      <section className="card portal-task">
        <h2>My goals</h2>
        {feedback.data && goals.length === 0 && <p className="muted">No goals yet.</p>}
        {goals.map((g) => (
          <GoalCard key={g.id} goal={g} />
        ))}
      </section>

      <section className="card portal-task">
        <h2>My corrective actions</h2>
        {actions.data && issuedActions.length === 0 && <p className="muted">No corrective actions.</p>}
        {issuedActions.map((a) => (
          <CorrectiveCard key={a.id} action={a} />
        ))}
      </section>
    </div>
  );
}

function OneOnOneCard({ meeting }: { meeting: FeedbackOneOnOne }) {
  return (
    <div className="portal-panel">
      <h3>
        {formatDay(meeting.held_on)}
        {meeting.next_on && <span className="muted"> · Next: {formatDay(meeting.next_on)}</span>}
      </h3>
      {meeting.notes && <p>{meeting.notes}</p>}
      {meeting.action_items.length > 0 && (
        <ul className="portal-more">
          {meeting.action_items.map((item, i) => (
            <li key={i}>
              <input type="checkbox" checked={item.done} disabled aria-label={item.text} /> {item.text}
              {item.due && <span className="muted"> · due {formatDay(item.due)}</span>}
              <span className="muted"> · {item.owner}</span>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

function GoalCard({ goal }: { goal: FeedbackGoal }) {
  const [open, setOpen] = useState(false);
  const checkIns = useQuery({
    queryKey: ["goal-check-ins", goal.id],
    queryFn: () => get<FeedbackGoalCheckIn[]>(`/goals/${goal.id}/check-ins`),
    enabled: open,
  });

  return (
    <div className="portal-panel">
      <div className="portal-task-head">
        <h3>{goal.title}</h3>
        <span className="muted">
          {GOAL_STATUS[goal.status]}
          {goal.due && ` · due ${formatDay(goal.due)}`}
        </span>
      </div>
      {goal.description && <p>{goal.description}</p>}
      <button type="button" className="secondary" onClick={() => setOpen((v) => !v)} aria-expanded={open}>
        {open ? "Hide check-ins" : "Show check-ins"}
      </button>
      {open && (
        <>
          <ErrorBanner error={checkIns.error} />
          {checkIns.isPending && <p className="muted">Loading check-ins…</p>}
          {checkIns.data && checkIns.data.length === 0 && <p className="muted">No check-ins yet.</p>}
          {checkIns.data && checkIns.data.length > 0 && (
            <ul className="comment-list">
              {checkIns.data.map((c) => (
                <li key={c.id}>
                  <strong>{c.progress_percent}%</strong> <span className="muted">{formatDay(c.at)}</span>
                  <p>{c.note}</p>
                </li>
              ))}
            </ul>
          )}
        </>
      )}
    </div>
  );
}

function CorrectiveCard({ action }: { action: CorrectiveAction }) {
  const qc = useQueryClient();
  const [typedName, setTypedName] = useState("");
  const [agreed, setAgreed] = useState(false);
  const [comment, setComment] = useState("");

  const acknowledge = useMutation({
    mutationFn: (body: AcknowledgeCorrectiveAction) =>
      post<AcknowledgedCorrectiveAction>(`/corrective-actions/${action.id}/acknowledge`, body),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["my-corrective-actions"] }),
  });

  function submit(e: FormEvent) {
    e.preventDefault();
    const body: AcknowledgeCorrectiveAction = { typed_name: typedName, consent: agreed };
    if (comment.trim() !== "") body.comment = comment;
    acknowledge.mutate(body);
  }

  const serverError = acknowledge.error instanceof ApiError ? acknowledge.error.field("typed_name") : undefined;
  const canAcknowledge = action.status === "issued";

  return (
    <div className="portal-panel">
      <div className="portal-task-head">
        <h3>
          {LEVEL[action.level]} <span className="muted">· {formatDay(action.incident_date)}</span>
        </h3>
        {action.acknowledged_at && (
          <span className="banner ok">Acknowledged {formatDay(action.acknowledged_at)}</span>
        )}
      </div>
      <p>
        <strong>{action.summary}</strong>
      </p>
      <p>{action.details}</p>
      <p>
        <strong>Expectations:</strong> {action.expectations}
      </p>
      <p>
        <strong>Consequences:</strong> {action.consequences}
      </p>
      {action.level === "pip" && action.pip_start && action.pip_end && (
        <p className="muted">
          Plan period: {formatDay(action.pip_start)} to {formatDay(action.pip_end)}
        </p>
      )}
      {canAcknowledge && (
        <form className="form portal-panel" onSubmit={submit}>
          <ErrorBanner error={acknowledge.error} />
          <Field label="Type your full legal name" error={serverError}>
            <input value={typedName} onChange={(e) => setTypedName(e.target.value)} autoComplete="name" required />
          </Field>
          <label className="field check">
            <input type="checkbox" checked={agreed} onChange={(e) => setAgreed(e.target.checked)} required />
            <span>{ESIGN_CONSENT}</span>
          </label>
          <Field label="Comment (optional)">
            <textarea value={comment} onChange={(e) => setComment(e.target.value)} rows={3} />
          </Field>
          <div className="row actions">
            <button type="submit" disabled={acknowledge.isPending || !agreed || typedName.trim() === ""}>
              {acknowledge.isPending ? "Saving…" : "Acknowledge"}
            </button>
          </div>
        </form>
      )}
    </div>
  );
}
