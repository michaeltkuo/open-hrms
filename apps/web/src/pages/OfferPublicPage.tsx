/** Your offer (public, no sign-in): read the letter, accept and sign, or decline. Built by WP-216. */
import { useState } from "react";
import { useMutation, useQuery } from "@tanstack/react-query";
import { useParams } from "react-router-dom";
import { ApiError, api } from "../lib/api";
import type { OfferAcceptResult, PublicOffer, SignInput } from "../lib/types";
import { ErrorBanner, Field } from "../components/ui";

type Outcome = "accepted" | "declined" | null;

const formatDate = (iso: string) =>
  new Date(`${iso}T00:00:00`).toLocaleDateString("en-US", { year: "numeric", month: "long", day: "numeric" });

export function OfferPublicPage() {
  const { token = "" } = useParams();
  const path = `/public/offers/${encodeURIComponent(token)}`;
  const [outcome, setOutcome] = useState<Outcome>(null);
  const [typedName, setTypedName] = useState("");
  const [consent, setConsent] = useState(false);
  const [showDecline, setShowDecline] = useState(false);
  const [reason, setReason] = useState("");

  // Once the candidate has answered, the link is spent: stop fetching it.
  const offer = useQuery({
    queryKey: ["public-offer", token],
    queryFn: () => api<PublicOffer>("GET", path),
    enabled: outcome === null,
  });

  const accept = useMutation({
    mutationFn: (body: SignInput) => api<OfferAcceptResult>("POST", `${path}/accept`, body),
    onSuccess: () => setOutcome("accepted"),
  });

  const decline = useMutation({
    mutationFn: (body: { reason: string | null }) => api<{ status: string }>("POST", `${path}/decline`, body),
    onSuccess: () => setOutcome("declined"),
  });

  if (outcome === "accepted") {
    return (
      <main className="public-page card">
        <h1>Thank you</h1>
        <p>Check your email to set up your account.</p>
      </main>
    );
  }
  if (outcome === "declined") {
    return (
      <main className="public-page card">
        <h1>Thank you</h1>
        <p>You have declined this offer.</p>
      </main>
    );
  }

  if (offer.isPending) {
    return (
      <main className="public-page card">
        <p className="muted">Loading your offer…</p>
      </main>
    );
  }

  if (offer.error instanceof ApiError && offer.error.status === 404) {
    return (
      <main className="public-page card">
        <h1>Offer not available</h1>
        <p>
          This offer link is no longer valid. It may have expired, been withdrawn, or already been answered.
        </p>
      </main>
    );
  }

  if (!offer.data) {
    return (
      <main className="public-page card">
        <ErrorBanner error={offer.error} />
      </main>
    );
  }

  const o = offer.data;

  function submit(e: React.FormEvent) {
    e.preventDefault();
    accept.mutate({ typed_name: typedName, consent });
  }

  return (
    <main className="public-page card">
      <h1>Your offer from {o.organization_name}</h1>
      <dl className="facts">
        <dt>Candidate</dt>
        <dd>{o.candidate_name}</dd>
        <dt>Position type</dt>
        <dd>{o.worker_type === "employee" ? "Employee" : "Contractor"}</dd>
        <dt>Start date</dt>
        <dd>{formatDate(o.start_date)}</dd>
        <dt>Offer expires</dt>
        <dd>{formatDate(o.expires_on)}</dd>
      </dl>

      <iframe title="Offer letter" className="offer-letter" srcDoc={o.letter_html} sandbox="" />

      <form className="form" onSubmit={submit}>
        <ErrorBanner error={accept.error} />
        <label className="field check">
          <input type="checkbox" checked={consent} onChange={(e) => setConsent(e.target.checked)} required />
          <span>{o.consent_text}</span>
        </label>
        <Field label="Type your full legal name" error={accept.error instanceof ApiError ? accept.error.field("typed_name") : undefined}>
          <input value={typedName} onChange={(e) => setTypedName(e.target.value)} autoComplete="name" required />
        </Field>
        <div className="row actions">
          <button type="submit" disabled={accept.isPending || !consent || typedName.trim() === ""}>
            {accept.isPending ? "Signing…" : "Accept and sign"}
          </button>
        </div>
      </form>

      <div>
        {showDecline ? (
          <form
            className="form"
            onSubmit={(e) => {
              e.preventDefault();
              decline.mutate({ reason: reason.trim() === "" ? null : reason.trim() });
            }}
          >
            <ErrorBanner error={decline.error} />
            <Field label="Reason (optional)">
              <textarea rows={3} value={reason} onChange={(e) => setReason(e.target.value)} />
            </Field>
            <div className="row actions">
              <button type="submit" className="danger" disabled={decline.isPending}>
                {decline.isPending ? "Declining…" : "Confirm decline"}
              </button>
              <button type="button" onClick={() => setShowDecline(false)}>
                Cancel
              </button>
            </div>
          </form>
        ) : (
          <button type="button" className="link" onClick={() => setShowDecline(true)}>
            Decline this offer
          </button>
        )}
      </div>
    </main>
  );
}
