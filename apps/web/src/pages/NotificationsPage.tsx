/** Notifications for the signed-in user. Built by WP-214. */
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useNavigate } from "react-router-dom";
import { get, post } from "../lib/api";
import type { AppNotification } from "../lib/types";
import { CheckCheck } from "lucide-react";
import { Button, ErrorBanner, PageHeader, StatusBadge, Table } from "../components/ui";

const formatWhen = (iso: string) => new Date(iso).toLocaleString("en-US");

export function NotificationsPage() {
  const qc = useQueryClient();
  const navigate = useNavigate();
  const list = useQuery({ queryKey: ["notifications"], queryFn: () => get<AppNotification[]>("/notifications") });

  const refresh = () => {
    qc.invalidateQueries({ queryKey: ["notifications"] });
    qc.invalidateQueries({ queryKey: ["notifications-unread-count"] });
  };
  const markRead = useMutation({
    mutationFn: (n: AppNotification) => post<AppNotification>(`/notifications/${n.id}/read`, {}),
    onSuccess: refresh,
  });
  const readAll = useMutation({
    mutationFn: () => post<{ updated: number }>("/notifications/read-all", {}),
    onSuccess: refresh,
  });

  const rows = list.data ?? [];
  const unreadCount = rows.filter((n) => n.read_at === null).length;

  /** Marks the notification read (when it was unread) and follows its link. */
  const open = (n: AppNotification) => {
    if (n.read_at === null) markRead.mutate(n);
    if (n.link) navigate(n.link);
  };

  return (
    <>
      <PageHeader
        title="Notifications"
        description="Updates and requests that need your attention."
        action={
          <Button variant="secondary" icon={CheckCheck} onClick={() => readAll.mutate()} disabled={unreadCount === 0 || readAll.isPending}>
            Mark all read
          </Button>
        }
      />
      <ErrorBanner error={list.error ?? markRead.error ?? readAll.error} />
      <Table
        rows={rows}
        empty="No notifications yet."
        rowClassName={(n) => (n.read_at === null ? "unread" : undefined)}
        columns={[
          {
            header: "Title",
            cell: (n) => (
              <button className="link" onClick={() => open(n)}>
                {n.title}
              </button>
            ),
          },
          { header: "Details", cell: (n) => n.body },
          { header: "Received", cell: (n) => formatWhen(n.created_at) },
          { header: "Status", cell: (n) => (n.read_at === null ? <StatusBadge status="unread" tone="info" label="Unread" /> : <StatusBadge status="read" label="Read" />) },
        ]}
      />
    </>
  );
}
