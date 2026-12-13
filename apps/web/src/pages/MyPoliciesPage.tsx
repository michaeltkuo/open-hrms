/** My policies: read each published policy and acknowledge the current version. Built by WP-216. */
import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { get, post, ApiError } from "../lib/api";
import type { MyPolicy, PolicyAcknowledgeInput } from "../lib/types";
import { ScrollText } from "lucide-react";
import { EmptyState, ErrorBanner, Field, PageHeader, StatusBadge } from "../components/ui";

/** Same wording as the server's e-signature consent (crates/core/src/signatures.rs CONSENT_TEXT). */
const ESIGN_CONSENT =
  "I agree to sign this document electronically. My typed name is my signature and has the same effect as a handwritten signature.";

const formatDate = (iso: string) =>
  new Date(iso).toLocaleDateString("en-US", { year: "numeric", month: "short", day: "numeric" });

export function MyPoliciesPage() {
  const policies = useQuery({ queryKey: ["my-policies"], queryFn: () => get<MyPolicy[]>("/me/policies") });
  const rows = policies.data ?? [];

  return (
    <div className="worker-portal">
      <PageHeader
        title="My policies"
        back={{ to: "/me", label: "My home" }}
        description="Read each policy and acknowledge the current version."
      />
      <ErrorBanner error={policies.error} />
      {policies.isPending && <p className="muted">Loading policies…</p>}
      {policies.data && rows.length === 0 && <EmptyState icon={ScrollText} title="No policies to read yet." />}
      {rows.map((p) => (
        <PolicyCard key={p.policy_id} policy={p} />
      ))}
    </div>
  );
}

function PolicyCard({ policy }: { policy: MyPolicy }) {
  const qc = useQueryClient();
  const [agreed, setAgreed] = useState(false);
  const [typedName, setTypedName] = useState("");
  const [esign, setEsign] = useState(false);

  const acknowledge = useMutation({
    mutationFn: (body: PolicyAcknowledgeInput) => post<unknown>(`/policies/${policy.policy_id}/acknowledge`, body),
    onSuccess: () => {
      qc.invalidateQueries({ queryKey: ["my-policies"] });
      qc.invalidateQueries({ queryKey: ["my-onboarding"] });
    },
  });

  function submit(e: React.FormEvent) {
    e.preventDefault();
    const body: PolicyAcknowledgeInput = {
      version: policy.version,
      consent: agreed && (!policy.requires_signature || esign),
    };
    if (policy.requires_signature) body.typed_name = typedName;
    acknowledge.mutate(body);
  }

  const serverError = acknowledge.error instanceof ApiError ? acknowledge.error.field("typed_name") : undefined;
  const acknowledged = policy.acknowledged_at !== null;

  return (
    <section className="card portal-task">
      <div className="portal-task-head">
        <h2>
          {policy.title} <span className="muted">v{policy.version}</span>
        </h2>
        {acknowledged ? (
          <StatusBadge status="acknowledged" label={`Acknowledged ${formatDate(policy.acknowledged_at ?? "")}`} />
        ) : (
          <StatusBadge status="pending" label="To acknowledge" />
        )}
      </div>
      <iframe title={policy.title} className="policy-body" srcDoc={policy.html} sandbox="" />
      {!acknowledged && (
        <form className="form portal-panel" onSubmit={submit}>
          <ErrorBanner error={acknowledge.error} />
          <label className="field check">
            <input type="checkbox" checked={agreed} onChange={(e) => setAgreed(e.target.checked)} required />
            <span>I have read and agree</span>
          </label>
          {policy.requires_signature && (
            <>
              <Field label="Type your full legal name" error={serverError}>
                <input value={typedName} onChange={(e) => setTypedName(e.target.value)} autoComplete="name" required />
              </Field>
              <label className="field check">
                <input type="checkbox" checked={esign} onChange={(e) => setEsign(e.target.checked)} required />
                <span>{ESIGN_CONSENT}</span>
              </label>
            </>
          )}
          <div className="form-actions">
            <button
              type="submit"
              disabled={
                acknowledge.isPending || !agreed || (policy.requires_signature && (!esign || typedName.trim() === ""))
              }
            >
              {acknowledge.isPending ? "Saving…" : "Acknowledge"}
            </button>
          </div>
        </form>
      )}
    </section>
  );
}
