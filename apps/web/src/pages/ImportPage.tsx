/** Import workers from CSV: check the file first (dry run), then import for real. Built by WP-214. */
import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { get, post } from "../lib/api";
import type { ImportProfile, ImportReport, ImportRequest, ImportRowStatus, LegalEmployer, WorkerType } from "../lib/types";
import { Button, ErrorBanner, Field, PageHeader, Section, StatusBadge, Table } from "../components/ui";

const ROW_LABEL: Record<ImportRowStatus, string> = {
  created: "Created",
  would_create: "Would create",
  duplicate: "Duplicate",
  error: "Error",
};
const ROW_TONE: Record<ImportRowStatus, "success" | "info" | "warning" | "danger"> = {
  created: "success",
  would_create: "info",
  duplicate: "warning",
  error: "danger",
};

/** A profile is sent by its saved id, or by name when it is built in (no id). */
const profileKey = (p: ImportProfile) => p.id ?? p.name;

export function ImportPage() {
  const qc = useQueryClient();
  const profiles = useQuery({ queryKey: ["import-profiles"], queryFn: () => get<ImportProfile[]>("/import-profiles") });
  const employers = useQuery({ queryKey: ["legal-employers"], queryFn: () => get<LegalEmployer[]>("/legal-employers") });

  const [chosenProfile, setChosenProfile] = useState("");
  const [chosenEmployer, setChosenEmployer] = useState("");
  const [workerType, setWorkerType] = useState<WorkerType>("employee");
  const [hireStarted, setHireStarted] = useState(false);
  const [csv, setCsv] = useState("");
  const [fileName, setFileName] = useState("");
  const [report, setReport] = useState<ImportReport | null>(null);
  const [localError, setLocalError] = useState<string | null>(null);

  // The first profile and the first active employer are used until the user picks another.
  const profileList = profiles.data ?? [];
  const employerList = (employers.data ?? []).filter((e) => e.active);
  const profile = chosenProfile || (profileList[0] ? profileKey(profileList[0]) : "");
  const employer = chosenEmployer || employerList[0]?.id || "";

  const run = useMutation({
    mutationFn: (v: { dryRun: boolean }) => {
      const body: ImportRequest = {
        profile,
        csv,
        legal_employer_id: employer,
        default_worker_type: workerType,
        dry_run: v.dryRun,
        hire_started: hireStarted,
      };
      return post<ImportReport>("/imports/workers", body);
    },
    onSuccess: (data) => {
      setReport(data);
      if (!data.dry_run) qc.invalidateQueries({ queryKey: ["workers"] });
    },
  });

  /** Reads the chosen file as text into the CSV field. */
  const readFile = (file: File | undefined) => {
    setReport(null);
    setLocalError(null);
    if (!file) return;
    setFileName(file.name);
    const reader = new FileReader();
    reader.onload = () => {
      if (typeof reader.result === "string") setCsv(reader.result);
    };
    reader.readAsText(file);
  };

  /** Checks that a file, profile and employer are ready before a request is sent. */
  const ready = (): boolean => {
    if (csv.trim() === "") {
      setLocalError("Choose a CSV file first.");
      return false;
    }
    if (!profile || !employer) {
      setLocalError("Choose a profile and a legal employer.");
      return false;
    }
    setLocalError(null);
    return true;
  };

  const checkFile = () => {
    if (ready()) run.mutate({ dryRun: true });
  };
  const importFile = () => {
    if (!ready()) return;
    if (window.confirm("Import these workers now? Rows that are not duplicates or errors will be created.")) {
      run.mutate({ dryRun: false });
    }
  };

  return (
    <>
      <PageHeader title="Import workers" description="Check a CSV file first, then import it for real." />
      <ErrorBanner error={profiles.error ?? employers.error ?? run.error ?? localError} />
      <Section title="Import from CSV">
      <form className="form" onSubmit={(e) => e.preventDefault()}>
        <div className="row">
        <Field label="Column profile">
          <select value={profile} onChange={(e) => setChosenProfile(e.target.value)}>
            {profileList.map((p) => (
              <option key={profileKey(p)} value={profileKey(p)}>
                {p.name}
                {p.builtin ? " (built in)" : ""}
              </option>
            ))}
          </select>
        </Field>
        <Field label="Legal employer">
          <select value={employer} onChange={(e) => setChosenEmployer(e.target.value)}>
            {employerList.map((e) => (
              <option key={e.id} value={e.id}>
                {e.name}
              </option>
            ))}
          </select>
        </Field>
        </div>
        <Field label="Default worker type">
          <select value={workerType} onChange={(e) => setWorkerType(e.target.value as WorkerType)}>
            <option value="employee">Employee</option>
            <option value="contractor">Contractor</option>
          </select>
        </Field>
        <label className="field check">
          <input type="checkbox" checked={hireStarted} onChange={(e) => setHireStarted(e.target.checked)} />
          <span>Hire workers whose start date has passed</span>
        </label>
        <Field label="CSV file" hint={fileName ? `Loaded ${fileName}` : undefined}>
          <input type="file" accept=".csv,text/csv" onChange={(e) => readFile(e.target.files?.[0])} />
        </Field>
        <div className="form-actions">
          <Button variant="secondary" onClick={checkFile} disabled={run.isPending}>
            Check file
          </Button>
          <button type="button" onClick={importFile} disabled={run.isPending}>
            Import
          </button>
        </div>
      </form>
      </Section>

      {report && (
        <Section title={report.dry_run ? "Check results" : "Import results"}>
          <p className="mt-0">
            {report.dry_run
              ? `Nothing was saved. ${report.rows.filter((r) => r.status === "would_create").length} row(s) would be created.`
              : `${report.created} worker(s) created.`}{" "}
            {report.duplicates} duplicate(s), {report.errors} error(s).
          </p>
          {report.note && <p className="muted">{report.note}</p>}
          <Table
            rows={report.rows}
            empty="The file has no data rows."
            columns={[
              { header: "Row", align: "right", cell: (r) => r.row },
              { header: "Name", cell: (r) => r.name },
              { header: "Status", cell: (r) => <StatusBadge status={r.status} label={ROW_LABEL[r.status]} tone={ROW_TONE[r.status]} /> },
              {
                header: "Errors",
                cell: (r) => r.errors.map((x) => `${x.field}: ${x.message}`).join("; ") || "—",
              },
            ]}
          />
        </Section>
      )}
    </>
  );
}
