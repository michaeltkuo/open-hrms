/** Reports (WP-512): run one of the six reports over a date range (hours can be grouped), read the table, download it
 * as CSV, and download one worker's audit export as JSON. Running reports needs ReportsRead (owner, HR admin, payroll
 * admin, accountant); the audit export also needs AuditRead (owner, HR admin). Other roles do not see those actions. */
import { useState } from "react";
import { useMutation, useQuery } from "@tanstack/react-query";
import { get, getToken } from "../lib/api";
import type { AccessRole, ReportCell, ReportTable, Worker } from "../lib/types";
import { Download } from "lucide-react";
import { Alert, Button, ErrorBanner, Field, FilterBar, PageHeader, Section, Table, Tabs, humanize } from "../components/ui";
import { workerName } from "./WorkersPage";
import { fmtHours, fmtMoney, useMe } from "./TimeEntriesPage";

const REPORT_ROLES: AccessRole[] = ["owner", "hr_admin", "payroll_admin", "accountant"];
const AUDIT_ROLES: AccessRole[] = ["owner", "hr_admin"];

/** How a report reads its dates: `range` needs from and to, `through` needs only `to`, `as_of` takes an optional `to`. */
type DateMode = "range" | "through" | "as_of";

interface ReportDef {
  name: string;
  label: string;
  dates: DateMode;
  groupable: boolean;
}

/** The reports the API serves (crates/store/src/reports.rs `run`). */
const REPORTS: ReportDef[] = [
  { name: "hours", label: "Hours worked", dates: "range", groupable: true },
  { name: "labor-cost", label: "Labor cost (scheduled vs. actual)", dates: "range", groupable: false },
  { name: "overtime", label: "Overtime", dates: "range", groupable: false },
  { name: "ytd-earnings", label: "Year-to-date earnings", dates: "through", groupable: false },
  { name: "onboarding", label: "Onboarding status", dates: "as_of", groupable: false },
  { name: "headcount", label: "Headcount and turnover", dates: "range", groupable: false },
];

const GROUPS = ["worker", "role", "location", "event", "period"] as const;

/** Local calendar day as YYYY-MM-DD, for date inputs. */
const isoDay = (d: Date) => `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;

const holds = (roles: AccessRole[] | undefined, allowed: AccessRole[]) =>
  roles !== undefined && roles.some((r) => allowed.includes(r));

/** Query string for one report run. Only the dates the report reads are sent. */
function reportParams(def: ReportDef, from: string, to: string, groupBy: string): URLSearchParams {
  const p = new URLSearchParams();
  if (def.dates === "range") {
    p.set("from", from);
    p.set("to", to);
  } else if (to) {
    p.set("to", to);
  }
  if (def.groupable && groupBy) p.set("group_by", groupBy);
  return p;
}

/** Fetches a path with the bearer token (a plain link cannot send it) and saves the bytes as a file. */
async function saveFile(path: string, filename: string): Promise<void> {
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

/** Column header: drops the `_cents` suffix and turns underscores into spaces. Minutes columns are shown as hours. */
const headerOf = (name: string) => humanize(name.replace(/_cents$/, "").replace(/minutes$/, "hours"));

/** One report cell. Cents show as money, minutes as hours with two decimals, other numbers as written. */
function formatCell(name: string, v: ReportCell): string {
  if (v === null) return "—";
  if (typeof v === "number" && name.endsWith("_cents")) return fmtMoney(v);
  if (typeof v === "number" && name.endsWith("minutes")) return fmtHours(v);
  if (typeof v === "number" && name === "hours") return v.toFixed(2);
  return String(v);
}

export function ReportsPage() {
  const me = useMe();
  const canRun = holds(me.data?.roles, REPORT_ROLES);
  const canAudit = holds(me.data?.roles, AUDIT_ROLES);

  const today = new Date();
  const [reportName, setReportName] = useState("hours");
  const [from, setFrom] = useState(isoDay(new Date(today.getFullYear(), today.getMonth(), 1)));
  const [to, setTo] = useState(isoDay(today));
  const [groupBy, setGroupBy] = useState("worker");
  const [workerId, setWorkerId] = useState("");
  const [auditFrom, setAuditFrom] = useState(from);
  const [auditTo, setAuditTo] = useState(to);
  const [view, setView] = useState<"report" | "audit">("report");

  const def = REPORTS.find((r) => r.name === reportName) ?? REPORTS[0];
  const params = reportParams(def, from, to, groupBy);
  const ready = def.dates === "range" ? from !== "" && to !== "" : def.dates === "through" ? to !== "" : true;

  const table = useQuery({
    queryKey: ["report", def.name, params.toString()],
    queryFn: () => get<ReportTable>(`/reports/${def.name}?${params.toString()}`),
    enabled: canRun && ready,
  });

  const workers = useQuery({
    queryKey: ["workers"],
    queryFn: () => get<Worker[]>("/workers"),
    enabled: canAudit,
  });

  const csv = useMutation({
    mutationFn: () => {
      const p = new URLSearchParams(params);
      p.set("format", "csv");
      return saveFile(`/reports/${def.name}?${p.toString()}`, `${def.name}.csv`);
    },
  });

  const audit = useMutation({
    mutationFn: () => {
      const p = new URLSearchParams({ worker_id: workerId, from: auditFrom, to: auditTo });
      return saveFile(`/reports/audit-export?${p.toString()}`, `audit-export-${workerId}.json`);
    },
  });

  const shownColumns = (t: ReportTable) => {
    // The hours report has both `minutes` and `hours`; show only `hours` so the table is not doubled.
    const hasHours = t.columns.includes("hours");
    return t.columns.map((name, index) => ({ name, index })).filter((c) => !(hasHours && c.name === "minutes"));
  };

  if (me.isLoading) return <p className="muted">Loading…</p>;

  const auditSection = canAudit && (
    <Section title="Audit export" description="One worker's audit trail for a date range, downloaded as JSON.">
      <ErrorBanner error={workers.error ?? audit.error} />
      <FilterBar>
        <Field label="Worker">
          <select value={workerId} onChange={(e) => setWorkerId(e.target.value)}>
            <option value="">Choose a worker</option>
            {(workers.data ?? []).map((w) => (
              <option key={w.id} value={w.id}>{workerName(w)}</option>
            ))}
          </select>
        </Field>
        <Field label="From">
          <input type="date" value={auditFrom} onChange={(e) => setAuditFrom(e.target.value)} />
        </Field>
        <Field label="To">
          <input type="date" value={auditTo} onChange={(e) => setAuditTo(e.target.value)} />
        </Field>
        <Button
          icon={Download}
          onClick={() => audit.mutate()}
          disabled={workerId === "" || auditFrom === "" || auditTo === "" || audit.isPending}
        >
          Download audit export
        </Button>
      </FilterBar>
    </Section>
  );

  const tabKey = view === "audit" ? "audit" : def.name;

  return (
    <>
      <PageHeader title="Reports" description="Run a report over a date range, or download it as CSV." />
      {!canRun && <Alert tone="info">Your role cannot run reports.</Alert>}

      {canRun && (
        <>
          <Tabs
            label="Reports"
            value={tabKey}
            onChange={(k) => {
              if (k === "audit") setView("audit");
              else {
                setReportName(k);
                setView("report");
              }
            }}
            tabs={[
              ...REPORTS.map((r) => ({ key: r.name, label: r.label })),
              ...(canAudit ? [{ key: "audit", label: "Audit export" }] : []),
            ]}
          />

          {view === "report" && (
            <Section
              title={def.label}
              action={
                <Button variant="secondary" icon={Download} onClick={() => csv.mutate()} disabled={!ready || csv.isPending}>
                  Download CSV
                </Button>
              }
            >
              <FilterBar>
                {def.dates === "range" && (
                  <Field label="From">
                    <input type="date" value={from} onChange={(e) => setFrom(e.target.value)} />
                  </Field>
                )}
                <Field
                  label={def.dates === "as_of" ? "As of" : def.dates === "through" ? "Through" : "To"}
                  hint={def.dates === "as_of" ? "Blank for today." : undefined}
                >
                  <input type="date" value={to} onChange={(e) => setTo(e.target.value)} />
                </Field>
                {def.groupable && (
                  <Field label="Group by">
                    <select value={groupBy} onChange={(e) => setGroupBy(e.target.value)}>
                      {GROUPS.map((g) => (
                        <option key={g} value={g}>{humanize(g)}</option>
                      ))}
                    </select>
                  </Field>
                )}
              </FilterBar>

              {!ready && <Alert tone="info">Choose the dates to run this report.</Alert>}
              <ErrorBanner error={table.error ?? csv.error} />

              {table.isLoading && ready ? (
                <p className="muted">Loading…</p>
              ) : table.data ? (
                <ReportTableView table={table.data} columns={shownColumns(table.data)} />
              ) : null}
            </Section>
          )}
          {view === "audit" && auditSection}
        </>
      )}
      {!canRun && auditSection}
    </>
  );
}

/** A report table with its shown columns. Empty results say so. */
function ReportTableView({ table, columns }: { table: ReportTable; columns: { name: string; index: number }[] }) {
  return (
    <Table<ReportCell[]>
      rows={table.rows}
      empty="No rows for these dates."
      columns={columns.map((c) => ({
        header: headerOf(c.name),
        key: c.name,
        align: table.rows.some((r) => typeof r[c.index] === "number") ? ("right" as const) : undefined,
        cell: (row: ReportCell[]) => formatCell(c.name, row[c.index] ?? null),
      }))}
    />
  );
}
