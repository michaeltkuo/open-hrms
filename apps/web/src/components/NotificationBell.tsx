/** Unread notification count in the sidebar, linking to /notifications. Built by WP-214. */
import { useQuery } from "@tanstack/react-query";
import { NavLink } from "react-router-dom";
import { get } from "../lib/api";
import type { UnreadCount } from "../lib/types";

export function NotificationBell() {
  const unread = useQuery({
    queryKey: ["notifications-unread-count"],
    queryFn: () => get<UnreadCount>("/notifications/unread-count"),
    refetchInterval: 60_000,
  });
  const count = unread.data?.count ?? 0;
  return <NavLink to="/notifications">{count > 0 ? `Notifications (${count})` : "Notifications"}</NavLink>;
}
