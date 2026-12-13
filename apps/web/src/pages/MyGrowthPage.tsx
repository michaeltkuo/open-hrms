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
import {
  Button,
  DescriptionList,
  EmptyState,
  ErrorBanner,
  Field,
  PageHeader,
  Section,
  StatusBadge,
  Tabs,
} from "../components/ui";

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

type GrowthTab = "feedback" | "one_on_ones" | "goals" | "actions";

export function MyGrowthPage() {
  const [tab, setTab] = useState<GrowthTab>("feedback");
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
      <PageHeader title="My growth" back={{ to: "/me", label: "My home" }} />
      <ErrorBanner error={feedback.error} />
      <ErrorBanner error={actions.error} />

      <Tabs
        label="Growth sections"
        value={tab}
        onChange={setTab}
        tabs={[
          { key: "feedback", label: "Feedback", count: notes.length },
          { key: "one_on_ones", label: "One-on-ones", count: oneOnOnes.length },
          { key: "goals", label: "Goals", count: goals.length },
          { key: "actions", label: "Corrective actions", count: issuedActions.length },
        ]}
      />

      {tab === "feedback" && (
        <Section title="Shared feedback">
          {feedback.isPending && <p className="muted">Loading feedback…</p>}
          {feedback.data && notes.length === 0 && (
            <EmptyState compact>No feedback has been shared with you yet.</EmptyState>
          )}
          {notes.length > 0 && (
            <ul className="comment-list">
              {notes.map((n) => (
                <li key={n.id}>
                  <div className="spread">
                    <strong>{NOTE_KIND[n.kind]}</strong>
                    <span className="subtle small">{formatDay(n.created_at)}</span>
                  </div>
                  <p>{n.body}</p>
                </li>
              ))}
            </ul>
          )}
        </Section>
      )}

      {tab === "one_on_ones" && (
        <Section title="Shared one-on-ones">
          {feedback.isPending && <p className="muted">Loading…</p>}
          {feedback.data && oneOnOnes.length === 0 && (
            <EmptyState compact>No one-on-ones have been shared with you.</EmptyState>
          )}
          {oneOnOnes.length > 0 && (
            <ul className="comment-list">
              {oneOnOnes.map((m) => (
                <li key={m.id}>
                  <OneOnOneCard meeting={m} />
                </li>
              ))}
            </ul>
          )}
        </Section>
      )}

      {tab === "goals" && (
        <Section title="My goals">
          {feedback.isPending && <p className="muted">Loading…</p>}
          {feedback.data && goals.length === 0 && <EmptyState compact>No goals yet.</EmptyState>}
          {goals.length > 0 && (
            <ul className="comment-list">
              {goals.map((g) => (
                <li key={g.id}>
                  <GoalCard goal={g} />
                </li>
              ))}
            </ul>
          )}
        </Section>
      )}

      {tab === "actions" && (
        <div className="stack">
          {actions.isPending && <p className="muted">Loading…</p>}
          {actions.data && issuedActions.length === 0 && <EmptyState>No corrective actions.</EmptyState>}
          {issuedActions.map((a) => (
            <CorrectiveCard key={a.id} action={a} />
          ))}
        </div>
      )}
    </div>
  );
}

function OneOnOneCard({ meeting }: { meeting: FeedbackOneOnOne }) {
  return (
    <div className="stack">
      <div className="spread">
        <strong>{formatDay(meeting.held_on)}</strong>
        {meeting.next_on && <span className="subtle small">Next: {formatDay(meeting.next_on)}</span>}
      </div>
      {meeting.notes && <p className="pre-wrap mt-0">{meeting.notes}</p>}
      {meeting.action_items.length > 0 && (
        <ul className="list">
          {meeting.action_items.map((item, i) => (
            <li key={i}>
              <label className="field check">
                <input type="checkbox" checked={item.done} disabled aria-label={item.text} />
                <span>{item.text}</span>
              </label>
              <span className="subtle small">
                {item.due && `Due ${formatDay(item.due)} · `}
                {item.owner}
              </span>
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
    <div className="portal-panel mt-0">
      <div className="portal-task-head">
        <h3>{goal.title}</h3>
        <span className="inline">
          {goal.due && <span className="subtle small">Due {formatDay(goal.due)}</span>}
          <StatusBadge status={goal.status} label={GOAL_STATUS[goal.status]} />
        </span>
      </div>
      {goal.description && <p>{goal.description}</p>}
      <Button variant="secondary" size="sm" onClick={() => setOpen((v) => !v)} aria-expanded={open}>
        {open ? "Hide check-ins" : "Show check-ins"}
      </Button>
      {open && (
        <>
          <ErrorBanner error={checkIns.error} />
          {checkIns.isPending && <p className="muted">Loading check-ins…</p>}
          {checkIns.data && checkIns.data.length === 0 && <p className="subtle">No check-ins yet.</p>}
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
    <Section
      title={LEVEL[action.level]}
      description={`Incident ${formatDay(action.incident_date)}`}
      action={
        action.acknowledged_at ? (
          <StatusBadge status="acknowledged" label={`Acknowledged ${formatDay(action.acknowledged_at)}`} />
        ) : (
          <StatusBadge status={action.status} />
        )
      }
    >
      <p>
        <strong>{action.summary}</strong>
      </p>
      <p className="pre-wrap">{action.details}</p>
      <DescriptionList
        items={[
          ["Expectations", action.expectations],
          ["Consequences", action.consequences],
        ]}
      />
      {action.level === "pip" && action.pip_start && action.pip_end && (
        <p className="muted">
          Plan period: {formatDay(action.pip_start)} to {formatDay(action.pip_end)}
        </p>
      )}
      {canAcknowledge && (
        <form className="form mt-4" onSubmit={submit}>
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
          <div className="form-actions">
            <Button type="submit" disabled={acknowledge.isPending || !agreed || typedName.trim() === ""}>
              {acknowledge.isPending ? "Saving…" : "Acknowledge"}
            </Button>
          </div>
        </form>
      )}
    </Section>
  );
}
