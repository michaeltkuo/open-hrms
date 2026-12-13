/** Worker page panel (WP-505): start an offboarding (its checklist is generated), then complete or waive tasks.
 * Hides itself when the API returns 403. Everything here needs `OffboardingManage` (owner and HR admin). */
import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ApiError, api, get, post } from "../lib/api";
import type { AccessRole, NewOffboarding, OffboardingDetail, OffboardingStatus, OffboardingTask, Separation } from "../lib/types";
import { Plus } from "lucide-react";
import { Button, DescriptionList, Drawer, EmptyState, ErrorBanner, Field, Section, StatusBadge, Table } from "./ui";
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

/** The offboarding cases query. The worker page reuses it to hide the Offboarding tab on 403. */
export const offboardingCasesQuery = (workerId: string) => ({
  queryKey: ["offboarding", workerId],
  queryFn: () => get<OffboardingDetail[]>(`/workers/${workerId}/offboarding`),
});

export function OffboardingPanel({ workerId }: { workerId: string }) {
  const qc = useQueryClient();
  const me = useCurrentUser();
  const cases = useQuery(offboardingCasesQuery(workerId));

  const [separation, setSeparation] = useState<Separation>("voluntary");
  const [lastDay, setLastDay] = useState("");
  const [noticeDate, setNoticeDate] = useState("");
  const [reason, setReason] = useState("");
  const [rehire, setRehire] = useState<"" | "yes" | "no">("");
  const [starting, setStarting] = useState(false);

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
      setStarting(false);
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

  const closeStart = () => {
    setStarting(false);
    start.reset();
  };
  const startButton = canManage && !hasOpen && (
    <Button variant="secondary" size="sm" icon={Plus} onClick={() => setStarting(true)}>Start offboarding</Button>
  );

  return (
    <div className="stack">
      <ErrorBanner error={failure ? errorText(failure) : null} />

      {(cases.data ?? []).length === 0 && (
        <Section title="Offboarding">
          <EmptyState compact action={startButton}>This worker is not being offboarded.</EmptyState>
        </Section>
      )}

      {(cases.data ?? []).map((c, i) => (
        <Section
          key={c.id}
          title={SEPARATION_LABELS[c.separation]}
          description={`Last day ${c.last_day}`}
          action={
            <div className="inline">
              <StatusBadge status={c.status} label={STATUS_LABELS[c.status]} />
              {i === 0 && startButton}
            </div>
          }
        >
          <div className="mb-4">
            <DescriptionList
              layout="grid"
              items={[
                ["Notice date", c.notice_date ?? "—"],
                ["Rehire eligible", c.rehire_eligible === null ? "Not set" : c.rehire_eligible ? "Yes" : "No"],
                ...(c.reason ? ([["Reason", c.reason]] as [string, string][]) : []),
              ]}
            />
          </div>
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
                    <StatusBadge status={t.status} />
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
        </Section>
      ))}

      {canManage && !hasOpen && (
        <Drawer
          open={starting}
          onClose={closeStart}
          title="Start offboarding"
          description="Creates the checklist for this worker's type and last day."
        >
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
            <ErrorBanner error={start.error ? errorText(start.error) : null} />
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
            <div className="form-actions">
              <button type="submit" disabled={start.isPending || lastDay === ""}>Start offboarding</button>
              <Button variant="secondary" onClick={closeStart}>Cancel</Button>
            </div>
          </form>
        </Drawer>
      )}
    </div>
  );
}
