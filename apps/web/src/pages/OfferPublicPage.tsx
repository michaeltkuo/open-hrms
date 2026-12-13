/** Your offer (public, no sign-in): read the letter, accept and sign, or decline. Built by WP-216. */
import { useState } from "react";
import { useMutation, useQuery } from "@tanstack/react-query";
import { useParams } from "react-router-dom";
import { ApiError, api } from "../lib/api";
import type { OfferAcceptResult, PublicOffer, SignInput } from "../lib/types";
import { DescriptionList, ErrorBanner, Field, PublicPage } from "../components/ui";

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
      <PublicPage narrow>
        <h1>Thank you</h1>
        <p>Check your email to set up your account.</p>
      </PublicPage>
    );
  }
  if (outcome === "declined") {
    return (
      <PublicPage narrow>
        <h1>Thank you</h1>
        <p>You have declined this offer.</p>
      </PublicPage>
    );
  }

  if (offer.isPending) {
    return (
      <PublicPage narrow>
        <p className="muted">Loading your offer…</p>
      </PublicPage>
    );
  }

  if (offer.error instanceof ApiError && offer.error.status === 404) {
    return (
      <PublicPage narrow>
        <h1>Offer not available</h1>
        <p>
          This offer link is no longer valid. It may have expired, been withdrawn, or already been answered.
        </p>
      </PublicPage>
    );
  }

  if (!offer.data) {
    return (
      <PublicPage>
        <ErrorBanner error={offer.error} />
      </PublicPage>
    );
  }

  const o = offer.data;

  function submit(e: React.FormEvent) {
    e.preventDefault();
    accept.mutate({ typed_name: typedName, consent });
  }

  return (
    <PublicPage>
      <h1>Your offer from {o.organization_name}</h1>
      <DescriptionList
        layout="grid"
        items={[
          ["Candidate", o.candidate_name],
          ["Position type", o.worker_type === "employee" ? "Employee" : "Contractor"],
          ["Start date", formatDate(o.start_date)],
          ["Offer expires", formatDate(o.expires_on)],
        ]}
      />

      <iframe title="Offer letter" className="offer-letter" srcDoc={o.letter_html} sandbox="" />

      <form className="form" onSubmit={submit}>
        <h2 className="mt-2">Accept and sign</h2>
        <ErrorBanner error={accept.error} />
        <label className="field check">
          <input type="checkbox" checked={consent} onChange={(e) => setConsent(e.target.checked)} required />
          <span>{o.consent_text}</span>
        </label>
        <Field label="Type your full legal name" error={accept.error instanceof ApiError ? accept.error.field("typed_name") : undefined}>
          <input value={typedName} onChange={(e) => setTypedName(e.target.value)} autoComplete="name" required />
        </Field>
        <button type="submit" disabled={accept.isPending || !consent || typedName.trim() === ""}>
          {accept.isPending ? "Signing…" : "Accept and sign"}
        </button>
      </form>

      <div className="public-foot">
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
            <div className="form-actions">
              <button type="submit" className="danger" disabled={decline.isPending}>
                {decline.isPending ? "Declining…" : "Confirm decline"}
              </button>
              <button type="button" className="secondary" onClick={() => setShowDecline(false)}>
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
    </PublicPage>
  );
}
