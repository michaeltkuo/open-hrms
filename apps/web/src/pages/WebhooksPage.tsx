/** Webhooks (WP-312, owner only): subscriptions with their URL and events, active toggle, secret rotation (the new
 * secret is shown once), a test event, and each subscription's delivery history. Other roles see a notice and no
 * data; the API refuses them anyway. */
import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, get, patch, post } from "../lib/api";
import type { CreatedWebhookSubscription, Uuid, WebhookDelivery, WebhookSubscription } from "../lib/types";
import { Plus, X } from "lucide-react";
import { Alert, Button, Drawer, ErrorBanner, Field, PageHeader, Section, StatusBadge, Table } from "../components/ui";
import { can, fieldError, fmtDateTime, useMe } from "./TimeEntriesPage";

/** Event names the server emits today. `*` subscribes to every event. Extra names can be typed in too. */
const KNOWN_EVENTS = [
  "*",
  "time_entry.created",
  "time_entry.updated",
  "timesheet.submitted",
  "timesheet.approved",
  "work_log.submitted",
  "work_log.approved",
  "pay_period.created",
  "contractor_payment.recorded",
  "shift.published",
  "shift.claimed",
  "shift.cancelled",
];

export function WebhooksPage() {
  const me = useMe();
  if (me.isLoading) return <PageHeader title="Webhooks" />;
  if (me.isError) {
    return (
      <>
        <PageHeader title="Webhooks" />
        <ErrorBanner error={me.error} />
      </>
    );
  }
  if (!can(me.data, "webhooksManage")) {
    return (
      <>
        <PageHeader title="Webhooks" />
        <Alert tone="info">Webhooks are available to the organization owner only.</Alert>
      </>
    );
  }
  return <WebhooksManager />;
}

function WebhooksManager() {
  const qc = useQueryClient();
  const [creating, setCreating] = useState(false);
  const [revealed, setRevealed] = useState<CreatedWebhookSubscription | null>(null);
  const [selectedId, setSelectedId] = useState<Uuid | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  const subs = useQuery({ queryKey: ["webhooks"], queryFn: () => get<WebhookSubscription[]>("/webhooks") });
  const deliveries = useQuery({
    queryKey: ["webhook-deliveries", selectedId],
    queryFn: () => get<WebhookDelivery[]>(`/webhooks/${selectedId}/deliveries`),
    enabled: selectedId !== null,
  });

  const refresh = () => {
    qc.invalidateQueries({ queryKey: ["webhooks"] });
    qc.invalidateQueries({ queryKey: ["webhook-deliveries"] });
  };

  // Each action is a separate request; `body` undefined sends no body (the server reads none).
  const act = useMutation({
    mutationFn: (req: { path: string; method?: "POST" | "PATCH"; body?: unknown }) =>
      req.method === "PATCH"
        ? patch<WebhookSubscription>(req.path, req.body)
        : req.body === undefined
          ? api<unknown>("POST", req.path)
          : post<unknown>(req.path, req.body),
    onSuccess: refresh,
  });

  const rotateMut = useMutation({
    mutationFn: (s: WebhookSubscription) => api<CreatedWebhookSubscription>("POST", `/webhooks/${s.id}/rotate-secret`),
    onSuccess: (created) => {
      setRevealed(created);
      refresh();
    },
  });

  const rotate = (s: WebhookSubscription) => {
    if (!window.confirm(`Rotate the signing secret for ${s.url}? The current secret stops working.`)) return;
    rotateMut.mutate(s);
  };

  return (
    <>
      <PageHeader
        title="Webhooks"
        description="Send events to your own systems as they happen."
        action={
          <Button
            icon={Plus}
            onClick={() => {
              setRevealed(null);
              setCreating(true);
            }}
          >
            New webhook
          </Button>
        }
      />
      <ErrorBanner error={subs.error ?? act.error ?? rotateMut.error} />
      {notice && <Alert tone="success">{notice}</Alert>}

      {revealed && (
        <Section
          className="mb-4"
          title={`Signing secret for ${revealed.url}`}
          action={<Button variant="ghost" size="sm" onClick={() => setRevealed(null)}>Dismiss</Button>}
        >
          <Alert tone="warning">Copy this secret now. It is shown once and cannot be retrieved later.</Alert>
          <code className="secret mt-3">{revealed.secret}</code>
        </Section>
      )}

      <Drawer open={creating} onClose={() => setCreating(false)} title="New webhook">
        {creating && (
          <WebhookForm
            onCreated={(c) => {
              setCreating(false);
              setRevealed(c);
              refresh();
            }}
            onClose={() => setCreating(false)}
          />
        )}
      </Drawer>

      {subs.isLoading ? (
        <p className="muted">Loading…</p>
      ) : (
        <Table<WebhookSubscription>
          rows={subs.data ?? []}
          empty="No webhook subscriptions yet."
          columns={[
            { header: "URL", cell: (s) => s.url },
            { header: "Events", cell: (s) => s.events.join(", ") },
            { header: "Status", cell: (s) => <StatusBadge status={s.active ? "active" : "disabled"} /> },
            {
              header: "",
              cell: (s) => (
                <div className="row-actions">
                  <button className="link" onClick={() => setSelectedId(s.id)}>Deliveries</button>
                  <button
                    className="link"
                    disabled={act.isPending}
                    onClick={() => act.mutate({ path: `/webhooks/${s.id}`, method: "PATCH", body: { active: !s.active } })}
                  >
                    {s.active ? "Disable" : "Enable"}
                  </button>
                  <button
                    className="link"
                    disabled={act.isPending}
                    onClick={() => {
                      setNotice(null);
                      act.mutate({ path: `/webhooks/${s.id}/test` }, { onSuccess: () => setNotice(`Test event queued for ${s.url}.`) });
                    }}
                  >
                    Send test
                  </button>
                  <button className="link" disabled={act.isPending} onClick={() => rotate(s)}>
                    Rotate secret
                  </button>
                </div>
              ),
            },
          ]}
        />
      )}

      {selectedId !== null && (
        <Section
          title="Deliveries"
          action={<Button variant="ghost" size="sm" icon={X} onClick={() => setSelectedId(null)}>Close</Button>}
        >
          <ErrorBanner error={deliveries.error} />
          {deliveries.isLoading ? (
            <p className="muted">Loading…</p>
          ) : (
            <Table<WebhookDelivery>
              rows={deliveries.data ?? []}
              empty="No deliveries yet."
              columns={[
                { header: "Event", cell: (d) => d.event },
                { header: "Status", cell: (d) => <StatusBadge status={d.status} /> },
                { header: "Attempts", align: "right", cell: (d) => d.attempts },
                { header: "Response", cell: (d) => d.last_status ?? "none" },
                { header: "Error", cell: (d) => d.last_error ?? "—" },
                { header: "Created", cell: (d) => fmtDateTime(d.created_at) },
                { header: "Delivered", cell: (d) => fmtDateTime(d.delivered_at) },
              ]}
            />
          )}
        </Section>
      )}
    </>
  );
}

/** Create a subscription. The parent shows the returned secret once. */
function WebhookForm({
  onCreated,
  onClose,
}: {
  onCreated: (c: CreatedWebhookSubscription) => void;
  onClose: () => void;
}) {
  const [url, setUrl] = useState("");
  const [picked, setPicked] = useState<string[]>(["*"]);
  const [extra, setExtra] = useState("");

  const events = [
    ...picked,
    ...extra
      .split(",")
      .map((x) => x.trim())
      .filter((x) => x !== "" && !picked.includes(x)),
  ];

  const create = useMutation({
    mutationFn: () => post<CreatedWebhookSubscription>("/webhooks", { url: url.trim(), events }),
    onSuccess: onCreated,
  });

  const toggle = (ev: string) =>
    setPicked((prev) => (prev.includes(ev) ? prev.filter((x) => x !== ev) : [...prev, ev]));

  return (
    <form
      className="form"
      onSubmit={(e) => {
        e.preventDefault();
        create.mutate();
      }}
    >
      <ErrorBanner error={create.error} />
      <Field label="Endpoint URL" error={fieldError(create.error, "url")}>
        <input type="url" required value={url} onChange={(e) => setUrl(e.target.value)} placeholder="https://" />
      </Field>
      <fieldset className="field">
        <legend>Events</legend>
        {KNOWN_EVENTS.map((ev) => (
          <label key={ev}>
            <input type="checkbox" checked={picked.includes(ev)} onChange={() => toggle(ev)} /> {ev}
          </label>
        ))}
      </fieldset>
      <Field label="Other event names" hint="Comma separated." error={fieldError(create.error, "events")}>
        <input value={extra} onChange={(e) => setExtra(e.target.value)} />
      </Field>
      <div className="form-actions">
        <button type="submit" disabled={create.isPending || url.trim() === "" || events.length === 0}>
          Create webhook
        </button>
        <Button variant="secondary" onClick={onClose}>Cancel</Button>
      </div>
    </form>
  );
}
