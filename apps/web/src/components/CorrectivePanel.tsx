/** Worker page panel (WP-502): corrective actions and PIPs. Draft, issue, then close with an outcome. Hides itself
 * when the API returns 403. Write controls follow `FeedbackWrite` in crates/core/src/auth.rs. */
import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ApiError, api, get, post } from "../lib/api";
import type { AccessRole, CorrectiveAction, CorrectiveLevel, CorrectiveStatus, NewCorrectiveAction, PipOutcome } from "../lib/types";
import { Plus } from "lucide-react";
import { Button, Drawer, ErrorBanner, Field, Section, StatusBadge, Table } from "./ui";
import { errorText, useCurrentUser } from "./TimeOffPanel";

const WRITE_ROLES: AccessRole[] = ["owner", "hr_admin", "manager"];

const LEVEL_LABELS: Record<CorrectiveLevel, string> = {
  verbal_warning: "Verbal warning",
  written_warning: "Written warning",
  final_warning: "Final warning",
  pip: "Performance improvement plan",
};

const STATUS_LABELS: Record<CorrectiveStatus, string> = {
  draft: "Draft",
  issued: "Issued, awaiting acknowledgement",
  acknowledged: "Acknowledged",
  closed: "Closed",
};

const OUTCOME_LABELS: Record<PipOutcome, string> = {
  successful: "Successful",
  extended: "Extended",
  unsuccessful: "Unsuccessful",
};

const day = (iso: string | null) => (iso ? new Date(iso).toLocaleDateString() : "—");

/** The corrective actions query. The worker page reuses it to hide the Performance tab on 403. */
export const correctiveActionsQuery = (workerId: string) => ({
  queryKey: ["corrective-actions", workerId],
  queryFn: () => get<CorrectiveAction[]>(`/workers/${workerId}/corrective-actions`),
});

const emptyForm = {
  level: "verbal_warning" as CorrectiveLevel,
  incidentDate: "",
  summary: "",
  details: "",
  expectations: "",
  consequences: "",
  pipStart: "",
  pipEnd: "",
};

export function CorrectivePanel({ workerId }: { workerId: string }) {
  const qc = useQueryClient();
  const me = useCurrentUser();
  const actions = useQuery(correctiveActionsQuery(workerId));
  const [form, setForm] = useState(emptyForm);
  const [drafting, setDrafting] = useState(false);
  const [closing, setClosing] = useState<{ id: string; outcome: PipOutcome | "" } | null>(null);

  const refresh = () => qc.invalidateQueries({ queryKey: ["corrective-actions", workerId] });

  const draft = useMutation({
    mutationFn: (body: NewCorrectiveAction) => post<CorrectiveAction>(`/workers/${workerId}/corrective-actions`, body),
    onSuccess: () => {
      setForm(emptyForm);
      setDrafting(false);
      refresh();
    },
  });

  const issue = useMutation({
    // Issuing takes no body.
    mutationFn: (id: string) => api<CorrectiveAction>("POST", `/corrective-actions/${id}/issue`),
    onSuccess: refresh,
  });

  const close = useMutation({
    mutationFn: (req: { id: string; outcome: PipOutcome | null }) =>
      post<CorrectiveAction>(`/corrective-actions/${req.id}/close`, { outcome: req.outcome }),
    onSuccess: () => {
      setClosing(null);
      refresh();
    },
  });

  if (actions.error instanceof ApiError && actions.error.status === 403) return null;

  const canWrite = !!me.data && me.data.roles.some((r) => WRITE_ROLES.includes(r));
  const isPip = form.level === "pip";
  const canDraft =
    form.incidentDate !== "" &&
    form.summary.trim() !== "" &&
    form.expectations.trim() !== "" &&
    form.consequences.trim() !== "" &&
    (!isPip || (form.pipStart !== "" && form.pipEnd !== ""));

  const submit = () => {
    draft.mutate({
      level: form.level,
      incident_date: form.incidentDate,
      summary: form.summary.trim(),
      details: form.details.trim(),
      expectations: form.expectations.trim(),
      consequences: form.consequences.trim(),
      pip_start: isPip ? form.pipStart : null,
      pip_end: isPip ? form.pipEnd : null,
    });
  };

  const closeTarget = closing ? actions.data?.find((a) => a.id === closing.id) : undefined;
  const closeNeedsOutcome = closeTarget?.level === "pip";
  const failure = draft.error ?? issue.error ?? close.error ?? actions.error;

  const closeDraft = () => {
    setDrafting(false);
    draft.reset();
  };
  const closeClose = () => {
    setClosing(null);
    close.reset();
  };

  return (
    <Section
      title="Corrective actions"
      action={canWrite && (
        <Button variant="secondary" size="sm" icon={Plus} onClick={() => setDrafting(true)}>New draft</Button>
      )}
    >
      <ErrorBanner error={failure ? errorText(failure) : null} />

      <Table
        rows={actions.data ?? []}
        empty="No corrective actions on record."
        columns={[
          { header: "Level", cell: (a: CorrectiveAction) => LEVEL_LABELS[a.level] },
          { header: "Incident", cell: (a: CorrectiveAction) => a.incident_date },
          {
            header: "Summary",
            cell: (a: CorrectiveAction) => (
              <>
                {a.summary}
                {a.level === "pip" && a.pip_start && a.pip_end && (
                  <small className="muted"><br />Plan {a.pip_start} to {a.pip_end}</small>
                )}
              </>
            ),
          },
          {
            header: "Status",
            cell: (a: CorrectiveAction) => (
              <>
                <StatusBadge status={a.status} label={STATUS_LABELS[a.status]} />
                {a.issued_at && <small className="muted"><br />Issued {day(a.issued_at)}</small>}
                {a.acknowledged_at && <small className="muted"><br />Acknowledged {day(a.acknowledged_at)}</small>}
                {a.outcome && <small className="muted"><br />Outcome: {OUTCOME_LABELS[a.outcome]}</small>}
              </>
            ),
          },
          ...(canWrite
            ? [{
                header: "",
                cell: (a: CorrectiveAction) => (
                  <div className="row-actions">
                    {a.status === "draft" && (
                      <button className="link" disabled={issue.isPending} onClick={() => issue.mutate(a.id)}>Issue</button>
                    )}
                    {(a.status === "issued" || a.status === "acknowledged") && (
                      <button className="link" onClick={() => setClosing({ id: a.id, outcome: "" })}>Close</button>
                    )}
                  </div>
                ),
              }]
            : []),
        ]}
      />

      <Drawer
        open={!!(closing && closeTarget)}
        onClose={closeClose}
        title={closeTarget ? `Close ${LEVEL_LABELS[closeTarget.level].toLowerCase()}` : "Close action"}
      >
        {closing && closeTarget && (
          <form
            className="form"
            onSubmit={(e) => {
              e.preventDefault();
              if (closeNeedsOutcome && closing.outcome === "") return;
              close.mutate({ id: closing.id, outcome: closing.outcome === "" ? null : closing.outcome });
            }}
          >
            <ErrorBanner error={close.error ? errorText(close.error) : null} />
            {closeNeedsOutcome && (
              <Field label="Outcome">
                <select value={closing.outcome} onChange={(e) => setClosing({ id: closing.id, outcome: e.target.value as PipOutcome | "" })}>
                  <option value="">Choose an outcome</option>
                  {(Object.keys(OUTCOME_LABELS) as PipOutcome[]).map((o) => (
                    <option key={o} value={o}>{OUTCOME_LABELS[o]}</option>
                  ))}
                </select>
              </Field>
            )}
            <div className="form-actions">
              <button type="submit" disabled={close.isPending || (closeNeedsOutcome && closing.outcome === "")}>Close action</button>
              <Button variant="secondary" onClick={closeClose}>Cancel</Button>
            </div>
          </form>
        )}
      </Drawer>

      {canWrite && (
        <Drawer open={drafting} onClose={closeDraft} title="New corrective action" description="Saved as a draft until issued." wide>
          <form className="form" onSubmit={(e) => { e.preventDefault(); if (canDraft) submit(); }}>
            <ErrorBanner error={draft.error ? errorText(draft.error) : null} />
            <div className="row">
              <Field label="Level">
                <select value={form.level} onChange={(e) => setForm({ ...form, level: e.target.value as CorrectiveLevel })}>
                  {(Object.keys(LEVEL_LABELS) as CorrectiveLevel[]).map((l) => (
                    <option key={l} value={l}>{LEVEL_LABELS[l]}</option>
                  ))}
                </select>
              </Field>
              <Field label="Incident date">
                <input type="date" value={form.incidentDate} onChange={(e) => setForm({ ...form, incidentDate: e.target.value })} />
              </Field>
            </div>
            {isPip && (
              <div className="row">
                <Field label="Plan starts">
                  <input type="date" value={form.pipStart} onChange={(e) => setForm({ ...form, pipStart: e.target.value })} />
                </Field>
                <Field label="Review date (plan ends)">
                  <input type="date" value={form.pipEnd} onChange={(e) => setForm({ ...form, pipEnd: e.target.value })} />
                </Field>
              </div>
            )}
            <Field label="Summary">
              <input value={form.summary} onChange={(e) => setForm({ ...form, summary: e.target.value })} />
            </Field>
            <Field label="Details">
              <textarea rows={3} value={form.details} onChange={(e) => setForm({ ...form, details: e.target.value })} />
            </Field>
            <Field label="Expectations">
              <textarea rows={2} value={form.expectations} onChange={(e) => setForm({ ...form, expectations: e.target.value })} />
            </Field>
            <Field label="Consequences">
              <textarea rows={2} value={form.consequences} onChange={(e) => setForm({ ...form, consequences: e.target.value })} />
            </Field>
            <div className="form-actions">
              <button type="submit" disabled={draft.isPending || !canDraft}>Save draft</button>
              <Button variant="secondary" onClick={closeDraft}>Cancel</Button>
            </div>
          </form>
        </Drawer>
      )}
    </Section>
  );
}
