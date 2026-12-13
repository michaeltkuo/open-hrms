/** Offers: list with a status filter, and a link to start a new offer. Built by WP-215. */
import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Link } from "react-router-dom";
import { Plus } from "lucide-react";
import { get } from "../lib/api";
import type { Offer, OfferStatus } from "../lib/types";
import { ErrorBanner, Field, FilterBar, PageHeader, StatusBadge, Table, humanize } from "../components/ui";

const STATUSES: OfferStatus[] = ["draft", "sent", "accepted", "declined", "expired", "void"];

export function OffersPage() {
  const [status, setStatus] = useState<"" | OfferStatus>("");
  const qs = status ? `?status=${status}` : "";
  const list = useQuery({ queryKey: ["offers", status], queryFn: () => get<Offer[]>(`/offers${qs}`) });

  return (
    <>
      <PageHeader
        title="Offers"
        description="Offer letters sent to candidates."
        action={
          <Link className="btn" to="/offers/new">
            <Plus size={16} aria-hidden />
            New offer
          </Link>
        }
      />
      <FilterBar>
        <Field label="Status">
          <select value={status} onChange={(e) => setStatus(e.target.value as "" | OfferStatus)}>
            <option value="">All</option>
            {STATUSES.map((s) => (
              <option key={s} value={s}>
                {humanize(s)}
              </option>
            ))}
          </select>
        </Field>
      </FilterBar>
      <ErrorBanner error={list.error} />
      <Table
        rows={list.data ?? []}
        empty={status ? `No ${humanize(status).toLowerCase()} offers.` : "No offers yet. Create one to start."}
        columns={[
          { header: "Candidate", cell: (o) => <Link to={`/offers/${o.id}`}>{`${o.candidate_first_name} ${o.candidate_last_name}`}</Link> },
          { header: "Type", cell: (o) => (o.worker_type === "contractor" ? "Contractor" : "Employee") },
          { header: "Start date", cell: (o) => o.start_date },
          { header: "Expires", cell: (o) => o.expires_on },
          { header: "Status", cell: (o) => <StatusBadge status={o.status} /> },
          { header: "Sent", cell: (o) => (o.sent_at ? new Date(o.sent_at).toLocaleDateString("en-US") : "—") },
        ]}
      />
    </>
  );
}
