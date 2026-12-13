/** HR cases (WP-503, human-only): the case list with a status filter, and a form to open a new case. Visible to
 * owners, HR admins and investigators; the list shows only the cases the signed-in account may see. */
import { useState } from "react";
import { Link } from "react-router-dom";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ApiError, get, post } from "../lib/api";
import type { Case, CaseStatus, CaseType, NewCase } from "../lib/types";
import { Plus } from "lucide-react";
import { Alert, Button, Drawer, ErrorBanner, Field, FilterBar, PageHeader, StatusBadge, Table } from "../components/ui";
import { errorText } from "../components/TimeOffPanel";

export const CASE_TYPE_LABELS: Record<CaseType, string> = {
  complaint: "Complaint",
  harassment_discrimination: "Harassment or discrimination",
  investigation: "Investigation",
  accommodation: "Accommodation",
  workplace_injury: "Workplace injury",
  other: "Other",
};

export const CASE_STATUS_LABELS: Record<CaseStatus, string> = {
  open: "Open",
  investigating: "Investigating",
  resolved: "Resolved",
  closed: "Closed",
};

export const INTAKE_LABELS: Record<string, string> = {
  hr: "HR",
  manager: "Manager",
  self: "Self-report",
  other: "Other",
};

const STATUS_FILTERS: { value: CaseStatus | "all"; label: string }[] = [
  { value: "all", label: "All" },
  { value: "open", label: "Open" },
  { value: "investigating", label: "Investigating" },
  { value: "resolved", label: "Resolved" },
  { value: "closed", label: "Closed" },
];

const emptyForm = {
  caseType: "complaint" as CaseType,
  title: "",
  summary: "",
  intakeChannel: "hr",
  openedOn: "",
};

export function CasesPage() {
  const qc = useQueryClient();
  const [status, setStatus] = useState<CaseStatus | "all">("all");
  const [form, setForm] = useState(emptyForm);
  const [adding, setAdding] = useState(false);

  const cases = useQuery({
    queryKey: ["cases", status],
    queryFn: () => get<Case[]>(status === "all" ? "/cases" : `/cases?status=${status}`),
  });

  const open = useMutation({
    mutationFn: (body: NewCase) => post<Case>("/cases", body),
    onSuccess: () => {
      setForm(emptyForm);
      setAdding(false);
      qc.invalidateQueries({ queryKey: ["cases"] });
    },
  });

  const forbidden = cases.error instanceof ApiError && cases.error.status === 403;
  const closeForm = () => {
    setAdding(false);
    setForm(emptyForm);
    open.reset();
  };
  const canSubmit = form.title.trim() !== "" && form.summary.trim() !== "";

  return (
    <>
      <PageHeader
        title="HR cases"
        description="Confidential. You see a case only if you are HR staff or assigned to it."
        action={!forbidden && <Button icon={Plus} onClick={() => setAdding(true)}>Open case</Button>}
      />
      {forbidden ? (
        <Alert tone="danger">HR cases are available to HR staff and assigned investigators only.</Alert>
      ) : (
        <>
          <FilterBar>
            <Field label="Status">
              <select value={status} onChange={(e) => setStatus(e.target.value as CaseStatus | "all")}>
                {STATUS_FILTERS.map((s) => <option key={s.value} value={s.value}>{s.label}</option>)}
              </select>
            </Field>
          </FilterBar>
          <ErrorBanner error={cases.error ? errorText(cases.error) : null} />
          <Table
            rows={cases.data ?? []}
            empty="No cases match this filter."
            columns={[
              { header: "Number", cell: (c: Case) => <Link to={`/cases/${c.id}`}>{c.number}</Link> },
              { header: "Title", cell: (c: Case) => c.title },
              { header: "Type", cell: (c: Case) => CASE_TYPE_LABELS[c.case_type] },
              { header: "Status", cell: (c: Case) => <StatusBadge status={c.status} label={CASE_STATUS_LABELS[c.status]} /> },
              { header: "Opened", cell: (c: Case) => c.opened_on },
              { header: "Intake", cell: (c: Case) => INTAKE_LABELS[c.intake_channel] ?? c.intake_channel },
            ]}
          />

          <Drawer open={adding} onClose={closeForm} title="Open a case">
            <form
              className="form"
              onSubmit={(e) => {
                e.preventDefault();
                if (!canSubmit) return;
                open.mutate({
                  case_type: form.caseType,
                  title: form.title.trim(),
                  summary: form.summary.trim(),
                  intake_channel: form.intakeChannel,
                  opened_on: form.openedOn === "" ? null : form.openedOn,
                });
              }}
            >
              <ErrorBanner error={open.error ? errorText(open.error) : null} />
              <Field label="Type">
                <select value={form.caseType} onChange={(e) => setForm({ ...form, caseType: e.target.value as CaseType })}>
                  {(Object.keys(CASE_TYPE_LABELS) as CaseType[]).map((t) => (
                    <option key={t} value={t}>{CASE_TYPE_LABELS[t]}</option>
                  ))}
                </select>
              </Field>
              <div className="row">
                <Field label="How it was raised">
                  <select value={form.intakeChannel} onChange={(e) => setForm({ ...form, intakeChannel: e.target.value })}>
                    {Object.keys(INTAKE_LABELS).map((k) => <option key={k} value={k}>{INTAKE_LABELS[k]}</option>)}
                  </select>
                </Field>
                <Field label="Opened on">
                  <input type="date" value={form.openedOn} onChange={(e) => setForm({ ...form, openedOn: e.target.value })} />
                </Field>
              </div>
              <Field label="Title">
                <input value={form.title} onChange={(e) => setForm({ ...form, title: e.target.value })} />
              </Field>
              <Field label="Summary">
                <textarea rows={4} value={form.summary} onChange={(e) => setForm({ ...form, summary: e.target.value })} />
              </Field>
              <div className="form-actions">
                <button type="submit" disabled={open.isPending || !canSubmit}>Open case</button>
                <Button variant="secondary" onClick={closeForm}>Cancel</Button>
              </div>
            </form>
          </Drawer>
        </>
      )}
    </>
  );
}
