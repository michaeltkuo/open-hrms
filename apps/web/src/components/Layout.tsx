import { NavLink, Outlet } from "react-router-dom";
import { useQuery } from "@tanstack/react-query";
import { get, signOut } from "../lib/api";
import { NotificationBell } from "./NotificationBell";

/** Left navigation. Work packages append entries here. */
const NAV: { to: string; label: string }[] = [
  { to: "/employers", label: "Legal employers" },
  { to: "/locations", label: "Work locations" },
  { to: "/roles", label: "Job roles" },
  { to: "/departments", label: "Departments" },
  { to: "/workers", label: "Workers" },
  { to: "/personnel-actions", label: "Personnel actions" },
  { to: "/offers", label: "Offers" },
  { to: "/onboarding", label: "Onboarding" },
  { to: "/documents", label: "Documents" },
  { to: "/policies", label: "Policies" },
  { to: "/templates", label: "Templates" },
  { to: "/pending-actions", label: "Pending agent actions" },
  { to: "/import", label: "Import workers" },
  { to: "/users", label: "Users" },
  { to: "/custom-fields", label: "Custom fields" },
  { to: "/audit", label: "Audit log" },
  { to: "/me", label: "My home" },
];

export function Layout() {
  const version = useQuery({ queryKey: ["version"], queryFn: () => get<{ version: string }>("/version") });
  return (
    <div className="shell">
      <nav className="sidebar">
        <div className="brand">Open HRMS</div>
        <NotificationBell />
        {NAV.map((n) => (
          <NavLink key={n.to} to={n.to}>
            {n.label}
          </NavLink>
        ))}
        <button className="link" onClick={signOut}>
          Sign out
        </button>
        <small className="muted version">v{version.data?.version ?? "…"}</small>
      </nav>
      <main className="content">
        <Outlet />
      </main>
    </div>
  );
}
