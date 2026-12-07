/** Worker page panel (WP-505): start an offboarding (its checklist is generated), then complete or waive tasks.
 * Hides itself when the API returns 403. Everything here needs `OffboardingManage` (owner and HR admin). */
import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ApiError, api, get, post } from "../lib/api";
import type { AccessRole, NewOffboarding, OffboardingDetail, OffboardingStatus, OffboardingTask, Separation } from "../lib/types";
import { ErrorBanner, Field, Table } from "./ui";
import { errorText, useCurrentUser } from "./TimeOffPanel";

const MANAGE_ROLES: AccessRole[] = ["owner", "hr_admin"];

export const SEPARATION_LABELS: Record<Separation, string> = {
  voluntary: "Voluntary resignation",
  involuntary: "Involuntary termination",
  end_of_contract: "End of contract",
  retirement: "Retirement",
  death: "Death",
  other: "Other",
};

const STATUS_LABELS: Record<OffboardingStatus, string> = {
  open: "Open",
  complete: "Complete",
  cancelled: "Cancelled",
};

const ASSIGNEE_LABELS: Record<string, string> = {
  employer: "Employer",
  worker: "Worker",
  manager: "Manager",
};

const isForbidden = (e: unknown) => e instanceof ApiError && e.status === 403;

export function OffboardingPanel({ workerId }: { workerId: string }) {
  const qc = useQueryClient();
  const me = useCurrentUser();
  const cases = useQuery({
    queryKey: ["offboarding", workerId],
    queryFn: () => get<OffboardingDetail[]>(`/workers/${workerId}/offboarding`),
  });

  const [separation, setSeparation] = useState<Separation>("voluntary");
  const [lastDay, setLastDay] = useState("");
  const [noticeDate, setNoticeDate] = useState("");
  const [reason, setReason] = useState("");
  const [rehire, setRehire] = useState<"" | "yes" | "no">("");

  const refresh = () => {
    qc.invalidateQueries({ queryKey: ["offboarding", workerId] });
    qc.invalidateQueries({ queryKey: ["offboarding-list"] });
  };

  const start = useMutation({
    mutationFn: (body: NewOffboarding) => post<OffboardingDetail>(`/workers/${workerId}/offboarding`, body),
    onSuccess: () => {
      setLastDay("");
      setNoticeDate("");
      setReason("");
      setRehire("");
      refresh();
    },
  });

  const completeTask = useMutation({
    // Completing a task takes no body.
    mutationFn: (id: string) => api<OffboardingTask>("POST", `/offboarding-tasks/${id}/complete`),
    onSuccess: refresh,
  });

  const waiveTask = useMutation({
    mutationFn: (req: { id: string; note: string }) => post<OffboardingTask>(`/offboarding-tasks/${req.id}/waive`, { note: req.note }),
    onSuccess: refresh,
  });

  if (isForbidden(cases.error)) return null;

  const canManage = !!me.data && me.data.roles.some((r) => MANAGE_ROLES.includes(r));
  const hasOpen = (cases.data ?? []).some((c) => c.status === "open");
  const failure = start.error ?? completeTask.error ?? waiveTask.error ?? cases.error;

  const waive = (t: OffboardingTask) => {
    const note = window.prompt(`Why is "${t.title}" being waived?`);
    if (!note || note.trim() === "") return;
    waiveTask.mutate({ id: t.id, note: note.trim() });
  };

  return (
    <div className="card">
      <h2>Offboarding</h2>
      <ErrorBanner error={failure ? errorText(failure) : null} />

      {(cases.data ?? []).length === 0 && <p className="muted">This worker is not being offboarded.</p>}

      {(cases.data ?? []).map((c) => (
        <div key={c.id} style={{ marginBottom: 20 }}>
          <dl className="facts">
            <dt>Status</dt>
            <dd>{STATUS_LABELS[c.status]}</dd>
            <dt>Separation</dt>
            <dd>{SEPARATION_LABELS[c.separation]}</dd>
            <dt>Last day</dt>
            <dd>{c.last_day}</dd>
            <dt>Notice date</dt>
            <dd>{c.notice_date ?? "—"}</dd>
            <dt>Rehire eligible</dt>
            <dd>{c.rehire_eligible === null ? "Not set" : c.rehire_eligible ? "Yes" : "No"}</dd>
            {c.reason && (
              <>
                <dt>Reason</dt>
                <dd>{c.reason}</dd>
              </>
            )}
          </dl>
          <Table
            rows={c.tasks}
            empty="No tasks."
            columns={[
              { header: "Task", cell: (t: OffboardingTask) => t.title },
              { header: "Owner", cell: (t: OffboardingTask) => ASSIGNEE_LABELS[t.assignee] ?? t.assignee },
              { header: "Due", cell: (t: OffboardingTask) => t.due_on ?? "—" },
              {
                header: "Status",
                cell: (t: OffboardingTask) => (
                  <>
                    {t.status}
                    {t.note && <small className="muted"><br />{t.note}</small>}
                  </>
                ),
              },
              ...(canManage
                ? [{
                    header: "",
                    cell: (t: OffboardingTask) =>
                      t.status === "open" && c.status === "open" ? (
                        <div className="row-actions">
                          <button className="link" disabled={completeTask.isPending} onClick={() => completeTask.mutate(t.id)}>Complete</button>
                          <button className="link" disabled={waiveTask.isPending} onClick={() => waive(t)}>Waive</button>
                        </div>
                      ) : null,
                  }]
                : []),
            ]}
          />
        </div>
      ))}

      {canManage && !hasOpen && (
        <form
          className="form"
          onSubmit={(e) => {
            e.preventDefault();
            if (lastDay === "") return;
            start.mutate({
              separation,
              reason: reason.trim() === "" ? null : reason.trim(),
              notice_date: noticeDate === "" ? null : noticeDate,
              last_day: lastDay,
              rehire_eligible: rehire === "" ? null : rehire === "yes",
            });
          }}
        >
          <h3>Start offboarding</h3>
          <div className="row">
            <Field label="Separation">
              <select value={separation} onChange={(e) => setSeparation(e.target.value as Separation)}>
                {(Object.keys(SEPARATION_LABELS) as Separation[]).map((s) => (
                  <option key={s} value={s}>{SEPARATION_LABELS[s]}</option>
                ))}
              </select>
            </Field>
            <Field label="Last day">
              <input type="date" value={lastDay} onChange={(e) => setLastDay(e.target.value)} />
            </Field>
          </div>
          <div className="row">
            <Field label="Notice date">
              <input type="date" value={noticeDate} onChange={(e) => setNoticeDate(e.target.value)} />
            </Field>
            <Field label="Rehire eligible">
              <select value={rehire} onChange={(e) => setRehire(e.target.value as "" | "yes" | "no")}>
                <option value="">Not set</option>
                <option value="yes">Yes</option>
                <option value="no">No</option>
              </select>
            </Field>
          </div>
          <Field label="Reason">
            <input value={reason} onChange={(e) => setReason(e.target.value)} />
          </Field>
          <button type="submit" disabled={start.isPending || lastDay === ""}>Start offboarding</button>
          <small className="muted">Starting creates the checklist for this worker's type and last day.</small>
        </form>
      )}
    </div>
  );
}
