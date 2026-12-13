/** My home: greeting, what needs doing, current pay agreement, personnel history. Built by WP-216. */
import { useQuery } from "@tanstack/react-query";
import { Link } from "react-router-dom";
import {
  CalendarClock,
  CalendarDays,
  CircleDollarSign,
  ClipboardCheck,
  ClipboardList,
  Clock,
  FileText,
  GraduationCap,
  LifeBuoy,
  LogOut,
  NotebookPen,
  ScrollText,
  TrendingUp,
  type LucideIcon,
} from "lucide-react";
import { ApiError, get } from "../lib/api";
import type { Agreement, MyPolicy, OnboardingChecklist, PersonnelAction, Worker } from "../lib/types";
import { ErrorBanner, PageHeader, Section, StatusBadge, Table, humanize } from "../components/ui";

const money = (cents: number) =>
  new Intl.NumberFormat("en-US", { style: "currency", currency: "USD" }).format(cents / 100);
const formatDate = (iso: string) =>
  new Date(`${iso}T00:00:00`).toLocaleDateString("en-US", { year: "numeric", month: "short", day: "numeric" });

/** Pages a worker can reach from here. Some are still stubs. */
const MORE: { to: string; label: string; icon: LucideIcon }[] = [
  { to: "/me/shifts", label: "Shifts", icon: CalendarDays },
  { to: "/me/clock", label: "Clock in and out", icon: Clock },
  { to: "/me/timesheet", label: "Timesheet", icon: ClipboardList },
  { to: "/me/work-logs", label: "Work logs", icon: NotebookPen },
  { to: "/me/time-off", label: "Time off", icon: CalendarClock },
  { to: "/me/pay", label: "Pay", icon: CircleDollarSign },
  { to: "/me/growth", label: "Growth", icon: TrendingUp },
  { to: "/me/training", label: "Training", icon: GraduationCap },
  { to: "/me/cases", label: "Cases", icon: LifeBuoy },
  { to: "/me/offboarding", label: "Offboarding", icon: LogOut },
];

function PortalCard({
  to,
  icon: Icon,
  title,
  status,
}: {
  to: string;
  icon: LucideIcon;
  title: string;
  status: string;
}) {
  return (
    <Link className="card portal-card" to={to}>
      <span className="portal-icon">
        <Icon size={18} aria-hidden />
      </span>
      <h2>{title}</h2>
      <p>{status}</p>
    </Link>
  );
}

export function MyHomePage() {
  const worker = useQuery({ queryKey: ["me-worker"], queryFn: () => get<Worker>("/me/worker") });
  const workerId = worker.data?.id;

  const checklist = useQuery({
    queryKey: ["my-onboarding"],
    queryFn: () => get<OnboardingChecklist>("/me/onboarding"),
  });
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
      <PageHeader title={name ? `Hi, ${name}` : "Welcome"} description="Your tasks, pay and schedule in one place." />
      <ErrorBanner error={worker.error instanceof ApiError && worker.error.status === 404 ? null : worker.error} />

      <section className="portal-cards" aria-label="Overview">
        <PortalCard to="/me/onboarding" icon={ClipboardCheck} title="Onboarding" status={onboardingText} />
        <PortalCard to="/me/policies" icon={ScrollText} title="Policies" status={policyText} />
        <PortalCard to="/me/documents" icon={FileText} title="Documents" status="View and download your files" />
        <PortalCard to="/me/time-off" icon={CalendarClock} title="Time off" status="Balances and requests" />
        <PortalCard to="/me/pay" icon={CircleDollarSign} title="Pay" status="Pay stubs and tax forms" />
        <PortalCard to="/me/shifts" icon={CalendarDays} title="Shifts" status="Your upcoming schedule" />
      </section>

      <div className="stack">
        {agreement.data && (
          <Section
            title="Current pay agreement"
            description={`Version ${agreement.data.version}, effective ${formatDate(agreement.data.effective_date)}`}
          >
            <Table
              rows={agreement.data.lines}
              empty="No pay lines."
              columns={[
                { header: "Basis", cell: (l) => humanize(l.basis) },
                {
                  header: "Amount",
                  align: "right",
                  cell: (l) =>
                    l.basis === "commission" && l.commission_bps !== null
                      ? `${(l.commission_bps / 100).toFixed(2)}%`
                      : money(l.amount),
                },
                { header: "Details", cell: (l) => l.description ?? l.unit_label ?? "" },
              ]}
            />
          </Section>
        )}

        {history.data && (
          <Section title="Personnel history">
            <Table
              rows={history.data}
              empty="No personnel actions yet."
              columns={[
                { header: "Effective", cell: (a) => formatDate(a.effective_date) },
                { header: "Action", cell: (a) => humanize(a.action_type) },
                { header: "Reason", cell: (a) => humanize(a.reason_code) },
                { header: "Status", cell: (a) => <StatusBadge status={a.status} /> },
              ]}
            />
          </Section>
        )}

        <Section title="More">
          <nav className="quick-links" aria-label="More pages">
            {MORE.map((m) => (
              <Link key={m.to} to={m.to}>
                <m.icon size={16} aria-hidden />
                {m.label}
              </Link>
            ))}
          </nav>
        </Section>
      </div>
    </div>
  );
}
