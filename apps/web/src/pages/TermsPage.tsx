/** Terminology (WP-512, WP-508): rename the UI terms this organization uses (e.g. "Event" to "Wedding"), reset a rename
 * to its default, and install a starter kit for a demo. Renaming and installing need OrgWrite (owner or HR admin); other
 * roles see the terms and kits read-only. */
import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, get, post } from "../lib/api";
import type { AccessRole, PayBasis, SetTerm, StarterKitInstall, StarterKitSummary, Term } from "../lib/types";
import { ErrorBanner, PageHeader, Table } from "../components/ui";
import { fmtMoney, useMe } from "./TimeEntriesPage";

const WRITE_ROLES: AccessRole[] = ["owner", "hr_admin"];

/** Default singular and plural per term. The API returns only the current term, so this mirrors `TERMS` in
 * crates/core/src/terminology.rs; it is used only for the "Default" column. */
const DEFAULT_TERMS: Record<string, [string, string]> = {
  worker: ["Worker", "Workers"],
  employee: ["Employee", "Employees"],
  contractor: ["Contractor", "Contractors"],
  event: ["Event", "Events"],
  shift: ["Shift", "Shifts"],
  job_role: ["Job role", "Job roles"],
  department: ["Department", "Departments"],
  work_location: ["Work location", "Work locations"],
  legal_employer: ["Legal employer", "Legal employers"],
  contracting_entity: ["Contracting entity", "Contracting entities"],
  manager: ["Manager", "Managers"],
  offer: ["Offer", "Offers"],
};

const payBasisLabel = (b: PayBasis) => b.replace(/_/g, " ");

export function TermsPage() {
  const qc = useQueryClient();
  const me = useMe();
  const canWrite = me.data !== undefined && me.data.roles.some((r) => WRITE_ROLES.includes(r));

  const [editing, setEditing] = useState<string | null>(null);
  const [draft, setDraft] = useState<SetTerm>({ singular: "", plural: "" });
  const [installed, setInstalled] = useState<StarterKitInstall | null>(null);

  const terms = useQuery({ queryKey: ["terms"], queryFn: () => get<Term[]>("/terms") });
  const kits = useQuery({ queryKey: ["starter-kits"], queryFn: () => get<StarterKitSummary[]>("/starter-kits") });

  const refreshTerms = () => qc.invalidateQueries({ queryKey: ["terms"] });

  const save = useMutation({
    mutationFn: ({ key, body }: { key: string; body: SetTerm }) => api<Term>("PUT", `/terms/${key}`, body),
    onSuccess: () => {
      setEditing(null);
      refreshTerms();
    },
  });

  const reset = useMutation({
    mutationFn: (key: string) => api<Term>("DELETE", `/terms/${key}`),
    onSuccess: () => {
      setEditing(null);
      refreshTerms();
    },
  });

  const install = useMutation({
    mutationFn: (key: string) => post<StarterKitInstall>(`/starter-kits/${key}/install`, {}),
    onSuccess: (r) => {
      setInstalled(r);
      refreshTerms();
    },
  });

  const startEdit = (t: Term) => {
    setEditing(t.key);
    setDraft({ singular: t.singular, plural: t.plural });
    save.reset();
  };

  const draftReady = draft.singular.trim() !== "" && draft.plural.trim() !== "";

  return (
    <>
      <PageHeader title="Terminology" />
      <ErrorBanner error={terms.error ?? kits.error ?? save.error ?? reset.error ?? install.error} />

      <h2>Terms</h2>
      {!canWrite && <p className="muted">Only the owner or an HR admin can change terms.</p>}
      {terms.isLoading ? (
        <p className="muted">Loading…</p>
      ) : (
        <Table<Term>
          rows={terms.data ?? []}
          empty="No terms are available."
          columns={[
            { header: "Key", cell: (t) => <code>{t.key}</code> },
            {
              header: "Default",
              cell: (t) => {
                const d = DEFAULT_TERMS[t.key];
                return d ? `${d[0]} / ${d[1]}` : "—";
              },
            },
            {
              header: "Your term",
              cell: (t) => {
                if (editing !== t.key) {
                  return (
                    <>
                      {t.singular} / {t.plural}
                      {t.custom && <span className="muted"> (custom)</span>}
                    </>
                  );
                }
                return (
                  <div className="row">
                    <input
                      aria-label={`Singular for ${t.key}`}
                      value={draft.singular}
                      onChange={(e) => setDraft({ ...draft, singular: e.target.value })}
                    />
                    <input
                      aria-label={`Plural for ${t.key}`}
                      value={draft.plural}
                      onChange={(e) => setDraft({ ...draft, plural: e.target.value })}
                    />
                  </div>
                );
              },
            },
            {
              header: "Actions",
              cell: (t) => {
                if (!canWrite) return null;
                if (editing === t.key) {
                  return (
                    <div className="row-actions">
                      <button onClick={() => save.mutate({ key: t.key, body: draft })} disabled={!draftReady || save.isPending}>
                        Save
                      </button>
                      <button className="link" onClick={() => setEditing(null)}>Cancel</button>
                    </div>
                  );
                }
                return (
                  <div className="row-actions">
                    <button className="link" onClick={() => startEdit(t)}>Rename</button>
                    {t.custom && (
                      <button className="link" onClick={() => reset.mutate(t.key)} disabled={reset.isPending}>
                        Reset
                      </button>
                    )}
                  </div>
                );
              },
            },
          ]}
        />
      )}

      <h2>Starter kits</h2>
      <p className="muted">A starter kit adds sample roles, departments, custom fields and term names for a demo. Items that already exist are skipped.</p>
      {installed && (
        <div className="banner ok">
          Installed {installed.key}: {installed.roles_created} roles ({installed.roles_skipped} skipped),{" "}
          {installed.departments_created} departments ({installed.departments_skipped} skipped),{" "}
          {installed.custom_fields_created} custom fields ({installed.custom_fields_skipped} skipped),{" "}
          {installed.terms_set} terms renamed.
        </div>
      )}
      {kits.isLoading ? (
        <p className="muted">Loading…</p>
      ) : (
        (kits.data ?? []).map((k) => (
          <section key={k.key} className="card starter-kit">
            <div className="row">
              <h3>{k.name}</h3>
              {canWrite && (
                <button onClick={() => install.mutate(k.key)} disabled={install.isPending}>
                  Install
                </button>
              )}
            </div>
            <p>{k.description}</p>
            <strong>Roles</strong>
            <ul>
              {k.roles.map((r) => (
                <li key={r.name}>
                  {r.name} ({payBasisLabel(r.default_pay_basis)}
                  {r.default_rate !== null ? `, ${fmtMoney(r.default_rate)}` : ""})
                </li>
              ))}
            </ul>
            {k.terms.length > 0 && (
              <>
                <strong>Term names</strong>
                <ul>
                  {k.terms.map((t) => (
                    <li key={t.key}>
                      {t.key}: {t.singular} / {t.plural}
                    </li>
                  ))}
                </ul>
              </>
            )}
          </section>
        ))
      )}
    </>
  );
}
