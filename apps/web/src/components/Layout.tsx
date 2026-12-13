import { useEffect, useState } from "react";
import { NavLink, Outlet, useLocation } from "react-router-dom";
import { useQuery } from "@tanstack/react-query";
import {
  BadgeCheck, BarChart3, Bot, Briefcase, Building2, CalendarClock, CalendarDays, CalendarRange, ChevronDown, Clock,
  FileSignature, FileText, FolderOpen, GraduationCap, Home, LayoutTemplate, ListChecks, LogOut, MapPin, Menu,
  Network, NotebookPen, Palmtree, PenLine, Receipt, ScrollText, Settings2, ShieldCheck, SlidersHorizontal, Upload,
  UserCog, UserMinus, UserPlus, Users, Wallet, Webhook, Archive, type LucideIcon, Hourglass, ClipboardList, CalendarCheck,
  Type,
} from "lucide-react";
import { get, signOut } from "../lib/api";
import { NotificationBell } from "./NotificationBell";

type NavItem = { to: string; label: string; icon: LucideIcon; end?: boolean };
type NavGroup = { title: string; items: NavItem[] };

/** Left navigation, grouped. Work packages add their entry to the group it belongs in. */
const NAV: NavGroup[] = [
  {
    title: "People",
    items: [
      { to: "/workers", label: "Workers", icon: Users },
      { to: "/personnel-actions", label: "Personnel actions", icon: PenLine },
      { to: "/offers", label: "Offers", icon: FileSignature },
      { to: "/onboarding", label: "Onboarding", icon: UserPlus },
      { to: "/offboarding", label: "Offboarding", icon: UserMinus },
      { to: "/documents", label: "Documents", icon: FolderOpen },
      { to: "/policies", label: "Policies", icon: ScrollText },
      { to: "/training", label: "Training", icon: GraduationCap },
      { to: "/cases", label: "HR cases", icon: Briefcase },
    ],
  },
  {
    title: "Time",
    items: [
      { to: "/schedule", label: "Schedule", icon: CalendarDays },
      { to: "/shift-board", label: "Shift board", icon: CalendarRange },
      { to: "/time", label: "Time entries", icon: Clock },
      { to: "/timesheets", label: "Timesheets", icon: ClipboardList },
      { to: "/work-logs", label: "Work logs", icon: NotebookPen },
      { to: "/time-off", label: "Time off", icon: Palmtree, end: true },
    ],
  },
  {
    title: "Pay",
    items: [
      { to: "/pay-runs", label: "Pay runs", icon: Wallet },
      { to: "/pay-inputs", label: "Pay inputs", icon: ListChecks },
      { to: "/pay-schedules", label: "Pay schedules", icon: CalendarClock },
      { to: "/contractor-payments", label: "Contractor payments", icon: Receipt },
      { to: "/year-end", label: "Year end", icon: CalendarCheck },
      { to: "/export-profiles", label: "Export profiles", icon: Archive },
    ],
  },
  {
    title: "Insights",
    items: [
      { to: "/reports", label: "Reports", icon: BarChart3 },
      { to: "/compliance", label: "Compliance", icon: ShieldCheck },
      { to: "/audit", label: "Audit log", icon: FileText },
    ],
  },
  {
    title: "Settings",
    items: [
      { to: "/employers", label: "Legal employers", icon: Building2 },
      { to: "/locations", label: "Work locations", icon: MapPin },
      { to: "/roles", label: "Job roles", icon: BadgeCheck },
      { to: "/departments", label: "Departments", icon: Network },
      { to: "/custom-fields", label: "Custom fields", icon: SlidersHorizontal },
      { to: "/templates", label: "Templates", icon: LayoutTemplate },
      { to: "/time-off/settings", label: "Time off settings", icon: Settings2 },
      { to: "/settings/terms", label: "Terminology", icon: Type },
      { to: "/users", label: "Users", icon: UserCog },
      { to: "/import", label: "Import workers", icon: Upload },
      { to: "/webhooks", label: "Webhooks", icon: Webhook },
      { to: "/pending-actions", label: "Agent actions", icon: Bot },
    ],
  },
];

const COLLAPSED_KEY = "hrms.nav.collapsed";

function readCollapsed(): string[] {
  try {
    return JSON.parse(localStorage.getItem(COLLAPSED_KEY) ?? "[]") as string[];
  } catch {
    return [];
  }
}

function Brand() {
  return (
    <div className="sidebar-brand">
      <span className="brand-mark">
        <Hourglass size={16} aria-hidden />
      </span>
      Open HRMS
    </div>
  );
}

function Item({ item }: { item: NavItem }) {
  const Icon = item.icon;
  return (
    <NavLink className="nav-link" to={item.to} end={item.end}>
      <Icon size={16} aria-hidden />
      {item.label}
    </NavLink>
  );
}

export function Layout() {
  const version = useQuery({ queryKey: ["version"], queryFn: () => get<{ version: string }>("/version") });
  const [collapsed, setCollapsed] = useState<string[]>(readCollapsed);
  const [navOpen, setNavOpen] = useState(false);
  const { pathname } = useLocation();

  useEffect(() => setNavOpen(false), [pathname]);

  const toggle = (title: string) => {
    const next = collapsed.includes(title) ? collapsed.filter((t) => t !== title) : [...collapsed, title];
    setCollapsed(next);
    localStorage.setItem(COLLAPSED_KEY, JSON.stringify(next));
  };

  return (
    <div className={`shell${navOpen ? " nav-open" : ""}`}>
      <header className="topbar">
        <button className="ghost icon-only" aria-label="Open menu" onClick={() => setNavOpen(true)}>
          <Menu size={18} aria-hidden />
        </button>
        <Brand />
      </header>
      <div className="scrim" onClick={() => setNavOpen(false)} />
      <aside className="sidebar-col">
      <nav className="sidebar" aria-label="Main">
        <Brand />
        <div className="sidebar-nav">
          <NavLink className="nav-link" to="/me" end>
            <Home size={16} aria-hidden />
            My home
          </NavLink>
          <NotificationBell />
          {NAV.map((g) => {
            const open = !collapsed.includes(g.title);
            const id = `nav-${g.title.toLowerCase()}`;
            return (
              <div className="nav-group" key={g.title}>
                <button className="nav-group-toggle" aria-expanded={open} aria-controls={id} onClick={() => toggle(g.title)}>
                  {g.title}
                  <ChevronDown size={14} aria-hidden />
                </button>
                {open && (
                  <div id={id}>
                    {g.items.map((item) => (
                      <Item key={item.to} item={item} />
                    ))}
                  </div>
                )}
              </div>
            );
          })}
        </div>
        <div className="sidebar-footer">
          <button className="nav-link as-button" onClick={signOut}>
            <LogOut size={16} aria-hidden />
            Sign out
          </button>
          <small className="version">v{version.data?.version ?? "…"}</small>
        </div>
      </nav>
      </aside>
      <main className="content">
        <div className="content-inner">
          <Outlet />
        </div>
      </main>
    </div>
  );
}

