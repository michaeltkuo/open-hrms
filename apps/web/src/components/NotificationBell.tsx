/** Unread notification count in the sidebar, linking to /notifications. Built by WP-214. */
import { useQuery } from "@tanstack/react-query";
import { NavLink } from "react-router-dom";
import { Bell } from "lucide-react";
import { get } from "../lib/api";
import type { UnreadCount } from "../lib/types";

export function NotificationBell() {
  const unread = useQuery({
    queryKey: ["notifications-unread-count"],
    queryFn: () => get<UnreadCount>("/notifications/unread-count"),
    refetchInterval: 60_000,
  });
  const count = unread.data?.count ?? 0;
  return (
    <NavLink className="nav-link" to="/notifications">
      <Bell size={16} aria-hidden />
      Notifications
      {count > 0 && (
        <span className="nav-count" aria-label={`${count} unread`}>
          {count}
        </span>
      )}
    </NavLink>
  );
}
