/** Compliance (WP-512, RPT-9): the open items that need attention, counted as overdue and due soon, each with a
 * severity badge and a link to act on it. Downloads the same list as CSV. The API needs OnboardingRead or ReportsRead
 * (owner, HR admin, payroll admin, manager, accountant); other roles see a notice instead. */
import { Link } from "react-router-dom";
import { useMutation, useQuery } from "@tanstack/react-query";
import { get, getToken } from "../lib/api";
import type { AccessRole, ComplianceItemKind, ComplianceReport, ComplianceSeverity } from "../lib/types";
import { Download } from "lucide-react";
import { Alert, Button, ErrorBanner, PageHeader, StatCard, StatusBadge, Table } from "../components/ui";
import { fmtDay, useMe } from "./TimeEntriesPage";

const COMPLIANCE_ROLES: AccessRole[] = ["owner", "hr_admin", "payroll_admin", "manager", "accountant"];

const KIND_LABELS: Record<ComplianceItemKind, string> = {
  i9_section1_missing: "I-9 Section 1 missing",
  i9_section2: "I-9 Section 2 open",
  new_hire_report: "New-hire report open",
  everify: "E-Verify case open",
  work_authorization_expiring: "Work authorization expiring",
  certification_expiring: "Certification expiring",
  policy_unacknowledged: "Policy not acknowledged",
  document_expiring: "Document expiring",
  offboarding_task: "Offboarding task open",
};

const SEVERITY_LABELS: Record<ComplianceSeverity, string> = {
  overdue: "Overdue",
  due_soon: "Due soon",
  info: "Info",
};

/** Fetches the CSV with the bearer token (a plain link cannot send it), then saves it as a file. */
async function saveCsv(path: string, filename: string): Promise<void> {
  const token = getToken();
  const res = await fetch(`/api/v1${path}`, {
    headers: token ? { authorization: `Bearer ${token}` } : {},
  });
  if (!res.ok) throw new Error(`Download failed (HTTP ${res.status}).`);
  const url = URL.createObjectURL(await res.blob());
  const link = document.createElement("a");
  link.href = url;
  link.download = filename;
  document.body.appendChild(link);
  link.click();
  link.remove();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}

export function CompliancePage() {
  const me = useMe();
  const allowed = me.data !== undefined && me.data.roles.some((r) => COMPLIANCE_ROLES.includes(r));

  const report = useQuery({
    queryKey: ["compliance"],
    queryFn: () => get<ComplianceReport>("/compliance"),
    enabled: allowed,
  });

  const csv = useMutation({
    mutationFn: () => saveCsv("/compliance?format=csv", "compliance.csv"),
  });

  if (me.isLoading) return <p className="muted">Loading…</p>;

  return (
    <>
      <PageHeader
        title="Compliance"
        description="Open items that need attention, by due date."
        action={
          allowed ? (
            <Button variant="secondary" icon={Download} onClick={() => csv.mutate()} disabled={csv.isPending}>
              Download CSV
            </Button>
          ) : undefined
        }
      />
      {!allowed && <Alert tone="info">Your role cannot view the compliance dashboard.</Alert>}
      {allowed && (
        <>
          <ErrorBanner error={report.error ?? csv.error} />
          {report.isLoading ? (
            <p className="muted">Loading…</p>
          ) : report.data ? (
            <>
              <div className="stats">
                <StatCard label="Overdue" value={report.data.counts.overdue} tone="danger" />
                <StatCard label="Due soon" value={report.data.counts.due_soon} tone="warning" />
              </div>
              <Table
                rows={report.data.items}
                empty="Nothing needs attention right now."
                columns={[
                  {
                    header: "Severity",
                    cell: (i) => <StatusBadge status={i.severity} label={SEVERITY_LABELS[i.severity]} />,
                  },
                  { header: "Type", cell: (i) => KIND_LABELS[i.kind] },
                  { header: "Item", cell: (i) => i.title },
                  { header: "Worker", cell: (i) => i.worker_name ?? "—" },
                  { header: "Due", cell: (i) => fmtDay(i.due_date) },
                  { header: "", key: "open", cell: (i) => <div className="row-actions"><Link to={i.link}>Open</Link></div> },
                ]}
              />
            </>
          ) : null}
        </>
      )}
    </>
  );
}
