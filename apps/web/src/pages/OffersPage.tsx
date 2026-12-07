/** Offers: list with a status filter, and a link to start a new offer. Built by WP-215. */
import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Link } from "react-router-dom";
import { get } from "../lib/api";
import type { Offer, OfferStatus } from "../lib/types";
import { ErrorBanner, PageHeader, Table } from "../components/ui";

const STATUSES: { value: OfferStatus; label: string }[] = [
  { value: "draft", label: "Draft" },
  { value: "sent", label: "Sent" },
  { value: "accepted", label: "Accepted" },
  { value: "declined", label: "Declined" },
  { value: "expired", label: "Expired" },
  { value: "void", label: "Void" },
];

const statusLabel = (s: OfferStatus) => STATUSES.find((x) => x.value === s)?.label ?? s;

export function OffersPage() {
  const [status, setStatus] = useState<"" | OfferStatus>("");
  const qs = status ? `?status=${status}` : "";
  const list = useQuery({ queryKey: ["offers", status], queryFn: () => get<Offer[]>(`/offers${qs}`) });

  return (
    <>
      <PageHeader
        title="Offers"
        action={<Link className="button" to="/offers/new">New offer</Link>}
      />
      <ErrorBanner error={list.error} />
      <div className="row-actions">
        <label className="field">
          <span>Status</span>
          <select value={status} onChange={(e) => setStatus(e.target.value as "" | OfferStatus)}>
            <option value="">All</option>
            {STATUSES.map((s) => (
              <option key={s.value} value={s.value}>
                {s.label}
              </option>
            ))}
          </select>
        </label>
      </div>
      <Table
        rows={list.data ?? []}
        empty={status ? `No ${statusLabel(status).toLowerCase()} offers.` : "No offers yet. Create one to start."}
        columns={[
          { header: "Candidate", cell: (o) => <Link to={`/offers/${o.id}`}>{`${o.candidate_first_name} ${o.candidate_last_name}`}</Link> },
          { header: "Type", cell: (o) => (o.worker_type === "contractor" ? "Contractor" : "Employee") },
          { header: "Start date", cell: (o) => o.start_date },
          { header: "Expires", cell: (o) => o.expires_on },
          { header: "Status", cell: (o) => statusLabel(o.status) },
          { header: "Sent", cell: (o) => (o.sent_at ? new Date(o.sent_at).toLocaleDateString("en-US") : "—") },
        ]}
      />
    </>
  );
}
