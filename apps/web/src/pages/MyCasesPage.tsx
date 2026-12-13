/** Report a concern, and see the status of my cases. Built by WP-513. */
import { useState, type FormEvent } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { get, post, ApiError } from "../lib/api";
import type { CaseStatus, CaseType, MyCase, NewSelfCase } from "../lib/types";
import { Send } from "lucide-react";
import { Alert, Button, ErrorBanner, Field, PageHeader, Section, StatusBadge, Table } from "../components/ui";

const CASE_TYPE: Record<CaseType, string> = {
  complaint: "Complaint",
  harassment_discrimination: "Harassment or discrimination",
  investigation: "Investigation",
  accommodation: "Accommodation",
  workplace_injury: "Workplace injury",
  other: "Other",
};

const CASE_STATUS: Record<CaseStatus, string> = {
  open: "Open",
  investigating: "Under review",
  resolved: "Resolved",
  closed: "Closed",
};

/** Field limits from crates/core/src/cases.rs validate_new_self_case. */
const TITLE_MAX = 200;
const SUMMARY_MAX = 5000;

/** Dates arrive as "YYYY-MM-DD" (no time zone); parse them as local dates. */
function formatDay(iso: string | null | undefined): string {
  if (!iso) return "";
  const d = new Date(iso.length === 10 ? `${iso}T00:00:00` : iso);
  return d.toLocaleDateString("en-US", { year: "numeric", month: "short", day: "numeric" });
}

export function MyCasesPage() {
  const qc = useQueryClient();
  const cases = useQuery({ queryKey: ["my-cases"], queryFn: () => get<MyCase[]>("/me/cases") });

  const [caseType, setCaseType] = useState<CaseType>("complaint");
  const [title, setTitle] = useState("");
  const [summary, setSummary] = useState("");
  const [sent, setSent] = useState<string | null>(null);

  const report = useMutation({
    mutationFn: (body: NewSelfCase) => post<MyCase>("/me/cases", body),
    onSuccess: (created) => {
      setSent(created.number);
      setTitle("");
      setSummary("");
      setCaseType("complaint");
      qc.invalidateQueries({ queryKey: ["my-cases"] });
    },
  });

  function submit(e: FormEvent) {
    e.preventDefault();
    setSent(null);
    report.mutate({ case_type: caseType, title: title.trim(), summary: summary.trim() });
  }

  const titleError = report.error instanceof ApiError ? report.error.field("title") : undefined;
  const summaryError = report.error instanceof ApiError ? report.error.field("summary") : undefined;

  return (
    <div className="worker-portal">
      <PageHeader title="Report a concern" back={{ to: "/me", label: "My home" }} />
      <ErrorBanner error={cases.error} />

      <Section title="Tell us what happened" description="HR reviews every report. You will see its status below.">
        <form className="form" onSubmit={submit}>
          <ErrorBanner error={report.error} />
          {sent && <Alert tone="success">Your report was sent. Reference {sent}.</Alert>}
          <Field label="Category">
            <select value={caseType} onChange={(e) => setCaseType(e.target.value as CaseType)}>
              {(Object.keys(CASE_TYPE) as CaseType[]).map((t) => (
                <option key={t} value={t}>
                  {CASE_TYPE[t]}
                </option>
              ))}
            </select>
          </Field>
          <Field label="Title" error={titleError}>
            <input value={title} onChange={(e) => setTitle(e.target.value)} maxLength={TITLE_MAX} required />
          </Field>
          <Field label="Describe the concern" error={summaryError}>
            <textarea
              value={summary}
              onChange={(e) => setSummary(e.target.value)}
              maxLength={SUMMARY_MAX}
              rows={6}
              required
            />
          </Field>
          <div className="form-actions">
            <Button
              type="submit"
              icon={Send}
              disabled={report.isPending || title.trim() === "" || summary.trim() === ""}
            >
              {report.isPending ? "Sending…" : "Send report"}
            </Button>
          </div>
        </form>
      </Section>

      <Section title="My reports" className="mt-6">
        {cases.isPending && <p className="muted">Loading reports…</p>}
        {cases.data && (
          <Table
            rows={cases.data}
            empty="You have not reported anything yet."
            columns={[
              { header: "Reference", cell: (r: MyCase) => r.number },
              { header: "Title", cell: (r: MyCase) => r.title },
              { header: "Category", cell: (r: MyCase) => CASE_TYPE[r.case_type] },
              {
                header: "Status",
                cell: (r: MyCase) => <StatusBadge status={r.status} label={CASE_STATUS[r.status]} />,
              },
              { header: "Opened", cell: (r: MyCase) => formatDay(r.opened_on) },
            ]}
          />
        )}
      </Section>
    </div>
  );
}
