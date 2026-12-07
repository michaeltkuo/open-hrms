/** My home: greeting, what needs doing, current pay agreement, personnel history. Built by WP-216. */
import { useQuery } from "@tanstack/react-query";
import { Link } from "react-router-dom";
import { ApiError, get } from "../lib/api";
import type { Agreement, MyPolicy, OnboardingChecklist, PersonnelAction, Worker } from "../lib/types";
import { ErrorBanner, PageHeader, Table } from "../components/ui";

const money = (cents: number) => new Intl.NumberFormat("en-US", { style: "currency", currency: "USD" }).format(cents / 100);
const label = (s: string) => s.replace(/_/g, " ");
const formatDate = (iso: string) =>
  new Date(`${iso}T00:00:00`).toLocaleDateString("en-US", { year: "numeric", month: "short", day: "numeric" });

/** Pages a worker can reach from here. Some are still stubs. */
const MORE: { to: string; label: string }[] = [
  { to: "/me/shifts", label: "Shifts" },
  { to: "/me/clock", label: "Clock in and out" },
  { to: "/me/timesheet", label: "Timesheet" },
  { to: "/me/work-logs", label: "Work logs" },
  { to: "/me/time-off", label: "Time off" },
  { to: "/me/pay", label: "Pay" },
  { to: "/me/growth", label: "Growth" },
  { to: "/me/training", label: "Training" },
  { to: "/me/cases", label: "Cases" },
  { to: "/me/offboarding", label: "Offboarding" },
];

export function MyHomePage() {
  const worker = useQuery({ queryKey: ["me-worker"], queryFn: () => get<Worker>("/me/worker") });
  const workerId = worker.data?.id;

  const checklist = useQuery({ queryKey: ["my-onboarding"], queryFn: () => get<OnboardingChecklist>("/me/onboarding") });
  const policies = useQuery({ queryKey: ["my-policies"], queryFn: () => get<MyPolicy[]>("/me/policies") });
  const agreement = useQuery({
    queryKey: ["my-agreement", workerId],
    queryFn: () => get<Agreement>(`/workers/${workerId}/agreements/current`),
    enabled: workerId !== undefined,
    retry: false,
  });
  const history = useQuery({
    queryKey: ["my-history", workerId],
    queryFn: () => get<PersonnelAction[]>(`/workers/${workerId}/history`),
    enabled: workerId !== undefined,
  });

  const name = worker.data ? (worker.data.preferred_name ?? worker.data.legal_first_name) : null;

  let onboardingText = "Loading…";
  if (checklist.data) {
    const open = checklist.data.tasks.filter((t) => t.status === "open").length;
    onboardingText = open === 0 ? "All tasks done" : `${open} open ${open === 1 ? "task" : "tasks"}`;
  } else if (checklist.error instanceof ApiError && checklist.error.status === 404) {
    onboardingText = "No onboarding checklist";
  } else if (checklist.error) {
    onboardingText = "Unavailable right now";
  }

  let policyText = "Loading…";
  if (policies.data) {
    const pending = policies.data.filter((p) => p.acknowledged_at === null).length;
    policyText = pending === 0 ? "All acknowledged" : `${pending} to acknowledge`;
  } else if (policies.error) {
    policyText = "Unavailable right now";
  }

  return (
    <div className="worker-portal">
      <PageHeader title={name ? `Hi, ${name}` : "Welcome"} />
      <ErrorBanner error={worker.error instanceof ApiError && worker.error.status === 404 ? null : worker.error} />

      <section className="portal-cards">
        <Link className="card portal-card" to="/me/onboarding">
          <h2>Onboarding</h2>
          <p>{onboardingText}</p>
        </Link>
        <Link className="card portal-card" to="/me/policies">
          <h2>Policies</h2>
          <p>{policyText}</p>
        </Link>
        <Link className="card portal-card" to="/me/documents">
          <h2>Documents</h2>
          <p>View and download your files</p>
        </Link>
      </section>

      {agreement.data && (
        <section className="card">
          <h2>Current pay agreement</h2>
          <p className="muted">
            Version {agreement.data.version}, effective {formatDate(agreement.data.effective_date)}
          </p>
          <Table
            rows={agreement.data.lines}
            empty="No pay lines."
            columns={[
              { header: "Basis", cell: (l) => label(l.basis) },
              {
                header: "Amount",
                cell: (l) =>
                  l.basis === "commission" && l.commission_bps !== null
                    ? `${(l.commission_bps / 100).toFixed(2)}%`
                    : money(l.amount),
              },
              { header: "Details", cell: (l) => l.description ?? l.unit_label ?? "" },
            ]}
          />
        </section>
      )}

      {history.data && (
        <section className="card">
          <h2>Personnel history</h2>
          <Table
            rows={history.data}
            empty="No personnel actions yet."
            columns={[
              { header: "Effective", cell: (a) => formatDate(a.effective_date) },
              { header: "Action", cell: (a) => label(a.action_type) },
              { header: "Reason", cell: (a) => label(a.reason_code) },
              { header: "Status", cell: (a) => label(a.status) },
            ]}
          />
        </section>
      )}

      <section className="card">
        <h2>More</h2>
        <ul className="portal-more">
          {MORE.map((m) => (
            <li key={m.to}>
              <Link to={m.to}>{m.label}</Link>
            </li>
          ))}
        </ul>
      </section>
    </div>
  );
}
