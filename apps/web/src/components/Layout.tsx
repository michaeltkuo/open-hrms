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
  { to: "/schedule", label: "Schedule" },
  { to: "/shift-board", label: "Shift board" },
  { to: "/time", label: "Time entries" },
  { to: "/timesheets", label: "Timesheets" },
  { to: "/work-logs", label: "Work logs" },
  { to: "/pay-schedules", label: "Pay schedules" },
  { to: "/webhooks", label: "Webhooks" },
  { to: "/time-off", label: "Time off" },
  { to: "/time-off/settings", label: "Time off settings" },
  { to: "/pay-runs", label: "Pay runs" },
  { to: "/pay-inputs", label: "Pay inputs" },
  { to: "/contractor-payments", label: "Contractor payments" },
  { to: "/year-end", label: "Year end" },
  { to: "/export-profiles", label: "Export profiles" },
  { to: "/cases", label: "HR cases" },
  { to: "/training", label: "Training" },
  { to: "/offboarding", label: "Offboarding" },
  { to: "/reports", label: "Reports" },
  { to: "/compliance", label: "Compliance" },
  { to: "/settings/terms", label: "Terminology" },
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
