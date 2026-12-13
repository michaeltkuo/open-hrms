/**
 * Shared UI pieces. Reuse these instead of writing new markup or CSS.
 * Styles live in `styles.css` (section 4, Components). See the "UI conventions"
 * section of docs/engineering/README.md for how pages are put together.
 */
import { useEffect, useRef, useState, type ButtonHTMLAttributes, type ReactNode } from "react";
import { Link } from "react-router-dom";
import { AlertTriangle, ArrowLeft, CheckCircle2, Hourglass, Info, Inbox, Search, X, XCircle, type LucideIcon } from "lucide-react";
import { ApiError } from "../lib/api";

/* ───────── Page structure ───────── */

/**
 * Page title row. `description` is one short sentence at most; `action` holds the
 * page's primary buttons (usually one "Add …" button that opens a Drawer).
 */
export function PageHeader({
  title,
  description,
  action,
  back,
}: {
  title: ReactNode;
  description?: ReactNode;
  action?: ReactNode;
  /** Link shown above the title, e.g. `{ to: "/workers", label: "Workers" }`. */
  back?: { to: string; label: string };
}) {
  return (
    <header className="page-header">
      <div className="page-header-text">
        {back && (
          <Link className="back-link" to={back.to}>
            <ArrowLeft size={14} aria-hidden /> {back.label}
          </Link>
        )}
        <h1>{title}</h1>
        {description && <p>{description}</p>}
      </div>
      {action && <div className="page-header-actions">{action}</div>}
    </header>
  );
}

/** Frame for pages shown without signing in (login, invite, reset, public offer). */
export function PublicPage({ children, narrow }: { children: ReactNode; narrow?: boolean }) {
  return (
    <main className={`public-page${narrow ? " narrow" : ""}`}>
      <div className="public-brand">
        <span className="brand-mark">
          <Hourglass size={16} aria-hidden />
        </span>
        Open HRMS
      </div>
      <div className="card public-card">{children}</div>
    </main>
  );
}

/** A card with an optional title row and actions. */
export function Section({
  title,
  description,
  action,
  children,
  className,
}: {
  title?: ReactNode;
  description?: ReactNode;
  action?: ReactNode;
  children: ReactNode;
  className?: string;
}) {
  return (
    <section className={`card${className ? ` ${className}` : ""}`}>
      {(title || action) && (
        <header className="section-head">
          <div>
            {title && <h2>{title}</h2>}
            {description && <p>{description}</p>}
          </div>
          {action}
        </header>
      )}
      {children}
    </section>
  );
}

/* ───────── Buttons ───────── */

type ButtonVariant = "primary" | "secondary" | "ghost" | "danger" | "link";

/** Button with a variant and an optional leading icon. A bare `<button>` is primary. */
export function Button({
  variant = "primary",
  size,
  icon: Icon,
  className,
  children,
  type = "button",
  ...rest
}: ButtonHTMLAttributes<HTMLButtonElement> & { variant?: ButtonVariant; size?: "sm"; icon?: LucideIcon }) {
  const cls = [variant === "primary" ? "" : variant, size ?? "", !children && Icon ? "icon-only" : "", className ?? ""]
    .filter(Boolean)
    .join(" ");
  return (
    <button type={type} className={cls || undefined} {...rest}>
      {Icon && <Icon size={size === "sm" ? 14 : 16} aria-hidden />}
      {children}
    </button>
  );
}

/* ───────── Forms ───────── */

export function Field({
  label,
  error,
  hint,
  children,
  className,
}: {
  label: string;
  error?: string;
  hint?: string;
  children: ReactNode;
  className?: string;
}) {
  return (
    <label className={`field${className ? ` ${className}` : ""}`}>
      <span>{label}</span>
      {children}
      {hint && !error && <small className="hint">{hint}</small>}
      {error && <small className="error">{error}</small>}
    </label>
  );
}

/** Search input with an icon, for filter bars. */
export function SearchInput({
  value,
  onChange,
  placeholder = "Search",
  label = "Search",
}: {
  value: string;
  onChange: (v: string) => void;
  placeholder?: string;
  label?: string;
}) {
  return (
    <label className="field search">
      <span className="sr-only">{label}</span>
      <Search size={16} aria-hidden />
      <input type="search" placeholder={placeholder} value={value} onChange={(e) => onChange(e.target.value)} />
    </label>
  );
}

/** Row of filters above a table. Put a SearchInput first, then Fields with selects. */
export function FilterBar({ children }: { children: ReactNode }) {
  return <div className="filter-bar">{children}</div>;
}

/* ───────── Feedback ───────── */

type Tone = "success" | "warning" | "danger" | "info" | "neutral";

const ALERT_ICON: Record<Exclude<Tone, "neutral">, LucideIcon> = {
  success: CheckCircle2,
  warning: AlertTriangle,
  danger: XCircle,
  info: Info,
};

/** A message box. Use `tone="danger"` for errors, `success` for confirmations. */
export function Alert({ tone = "info", title, children }: { tone?: Exclude<Tone, "neutral">; title?: ReactNode; children?: ReactNode }) {
  const Icon = ALERT_ICON[tone];
  return (
    <div className={`alert ${tone}`} role={tone === "danger" ? "alert" : "status"}>
      <Icon size={16} aria-hidden />
      <div className="alert-body">
        {title && <strong>{title}</strong>}
        {title && children ? <div>{children}</div> : children}
      </div>
    </div>
  );
}

/** Shows a non-field error from a failed mutation or query. */
export function ErrorBanner({ error }: { error: unknown }) {
  if (!error) return null;
  const msg = error instanceof ApiError ? error.message : String(error);
  return <Alert tone="danger">{msg}</Alert>;
}

/** A small colored label. Always has text, so it never relies on color alone. */
export function Badge({ tone = "neutral", children, dot = true }: { tone?: Tone; children: ReactNode; dot?: boolean }) {
  return <span className={`badge ${tone === "neutral" ? "" : tone}${dot ? "" : " no-dot"}`}>{children}</span>;
}

const SUCCESS = new Set([
  "active", "approved", "accepted", "acknowledged", "achieved", "applied", "booked", "collected", "complete",
  "completed", "confirmed", "current", "delivered", "done", "filed", "included", "paid", "published", "resolved",
  "signed", "successful", "taken", "exported", "finalized", "ok", "yes",
]);
const WARNING = new Set([
  "pending", "due_soon", "expiring_soon", "expiring", "proposed", "queued", "review", "submitted", "investigating",
  "extended", "data_ready", "missing", "warn", "not_started", "requested", "awaiting",
]);
const DANGER = new Set([
  "terminated", "rejected", "denied", "declined", "overdue", "expired", "failed", "error", "unsuccessful", "void",
  "voided", "missed_punch", "overlap", "final_warning",
]);
const INFO = new Set(["open", "onboarding", "offered", "sent", "issued", "in_progress", "assigned", "candidate", "scheduled", "created"]);

/** Tone for a status value such as "active" or "due_soon". Unknown values are neutral. */
export function statusTone(status: string): Tone {
  const s = status.toLowerCase();
  if (SUCCESS.has(s)) return "success";
  if (WARNING.has(s)) return "warning";
  if (DANGER.has(s)) return "danger";
  if (INFO.has(s)) return "info";
  return "neutral";
}

/** "due_soon" → "Due soon". */
export const humanize = (s: string) => {
  const w = s.replace(/_/g, " ");
  return w.charAt(0).toUpperCase() + w.slice(1);
};

/** Badge for an enum status value. Pass `label` to override the text. */
export function StatusBadge({ status, label, tone }: { status: string; label?: ReactNode; tone?: Tone }) {
  return <Badge tone={tone ?? statusTone(status)}>{label ?? humanize(status)}</Badge>;
}

/** Friendly placeholder for an empty list. */
export function EmptyState({
  title,
  children,
  action,
  icon: Icon = Inbox,
  compact,
}: {
  title?: ReactNode;
  children?: ReactNode;
  action?: ReactNode;
  icon?: LucideIcon;
  compact?: boolean;
}) {
  return (
    <div className={`empty${compact ? " compact" : ""}`}>
      <span className="empty-icon">
        <Icon size={20} aria-hidden />
      </span>
      {title && <strong>{title}</strong>}
      {children && <p>{children}</p>}
      {action}
    </div>
  );
}

/* ───────── Data display ───────── */

type Column<T> = { header: ReactNode; cell: (r: T) => ReactNode; align?: "right"; key?: string };

export function Table<T>({
  rows,
  columns,
  empty,
  emptyAction,
  rowClassName,
}: {
  rows: T[];
  columns: Column<T>[];
  /** Shown when there are no rows. */
  empty: ReactNode;
  emptyAction?: ReactNode;
  rowClassName?: (r: T) => string | undefined;
}) {
  if (rows.length === 0) return <EmptyState compact action={emptyAction}>{empty}</EmptyState>;
  const keyOf = (c: Column<T>, i: number) => c.key ?? (typeof c.header === "string" && c.header ? c.header : `col-${i}`);
  return (
    <div className="table-wrap">
      <table>
        <thead>
          <tr>
            {columns.map((c, i) => (
              <th key={keyOf(c, i)} className={c.align === "right" ? "num" : undefined}>
                {c.header}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {rows.map((r, i) => (
            <tr key={i} className={rowClassName?.(r)}>
              {columns.map((c, j) => (
                <td key={keyOf(c, j)} className={c.align === "right" ? "num" : undefined}>
                  {c.cell(r)}
                </td>
              ))}
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

/** Label/value pairs. `layout="grid"` lays them out in columns for summary headers. */
export function DescriptionList({ items, layout = "rows" }: { items: [ReactNode, ReactNode][]; layout?: "rows" | "grid" }) {
  if (layout === "grid") {
    return (
      <dl className="facts grid">
        {items.map(([k, v], i) => (
          <div key={i}>
            <dt>{k}</dt>
            <dd>{v}</dd>
          </div>
        ))}
      </dl>
    );
  }
  return (
    <dl className="facts">
      {items.map(([k, v], i) => (
        <FactRow key={i} k={k} v={v} />
      ))}
    </dl>
  );
}
function FactRow({ k, v }: { k: ReactNode; v: ReactNode }) {
  return (
    <>
      <dt>{k}</dt>
      <dd>{v}</dd>
    </>
  );
}

/** A headline number. */
export function StatCard({ label, value, hint, tone }: { label: ReactNode; value: ReactNode; hint?: ReactNode; tone?: "danger" | "warning" }) {
  return (
    <div className={`stat${tone ? ` ${tone}` : ""}`}>
      <span className="stat-label">{label}</span>
      <span className="stat-value">{value}</span>
      {hint && <span className="stat-hint">{hint}</span>}
    </div>
  );
}

/** Initials in a circle. */
export function Avatar({ name, size }: { name: string; size?: "lg" }) {
  const initials = name
    .split(/\s+/)
    .filter(Boolean)
    .slice(0, 2)
    .map((p) => p[0]?.toUpperCase())
    .join("");
  return (
    <span className={`avatar${size ? ` ${size}` : ""}`} aria-hidden>
      {initials || "?"}
    </span>
  );
}

/* ───────── Navigation within a page ───────── */

/** Tab strip. Controlled: pass `value` and `onChange`; render the active panel yourself. */
export function Tabs<K extends string>({
  tabs,
  value,
  onChange,
  label = "Sections",
}: {
  tabs: { key: K; label: ReactNode; count?: number }[];
  value: K;
  onChange: (k: K) => void;
  label?: string;
}) {
  return (
    <div className="tabs" role="tablist" aria-label={label}>
      {tabs.map((t) => (
        <button key={t.key} type="button" role="tab" aria-selected={t.key === value} onClick={() => onChange(t.key)}>
          {t.label}
          {t.count !== undefined && <span className="tab-count">{t.count}</span>}
        </button>
      ))}
    </div>
  );
}

/* ───────── Overlays ───────── */

/**
 * Side panel for create/edit forms, built on the native <dialog>. Render it always
 * and toggle `open`; Escape and the backdrop close it via `onClose`.
 */
export function Drawer({
  open,
  onClose,
  title,
  description,
  children,
  wide,
}: {
  open: boolean;
  onClose: () => void;
  title: ReactNode;
  description?: ReactNode;
  children: ReactNode;
  wide?: boolean;
}) {
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const d = ref.current;
    if (!d) return;
    if (open && !d.open) d.showModal();
    if (!open && d.open) d.close();
  }, [open]);
  return (
    <dialog
      ref={ref}
      className={`drawer${wide ? " wide" : ""}`}
      onClose={onClose}
      onCancel={(e) => {
        e.preventDefault();
        onClose();
      }}
      onMouseDown={(e) => {
        if (e.target === ref.current) onClose();
      }}
    >
      {open && (
        <>
          <header className="drawer-head">
            <div>
              <h2>{title}</h2>
              {description && <p>{description}</p>}
            </div>
            <Button variant="ghost" size="sm" icon={X} aria-label="Close" onClick={onClose} />
          </header>
          <div className="drawer-body">{children}</div>
        </>
      )}
    </dialog>
  );
}

/** Open/closed state for a Drawer, with the record being edited (if any). */
export function useDrawer<T = never>() {
  const [state, setState] = useState<{ open: boolean; item: T | null }>({ open: false, item: null });
  return {
    open: state.open,
    item: state.item,
    openNew: () => setState({ open: true, item: null }),
    openWith: (item: T) => setState({ open: true, item }),
    close: () => setState({ open: false, item: null }),
  };
}

export const US_STATES = ["AL","AK","AZ","AR","CA","CO","CT","DE","DC","FL","GA","HI","ID","IL","IN","IA","KS","KY","LA","ME","MD","MA","MI","MN","MS","MO","MT","NE","NV","NH","NJ","NM","NY","NC","ND","OH","OK","OR","PA","RI","SC","SD","TN","TX","UT","VT","VA","WA","WV","WI","WY","PR"];
