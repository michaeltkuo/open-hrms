/** Login accounts: list, create, and send invites. Built by WP-214. */
import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ApiError, api, get, post } from "../lib/api";
import type {
  AccessRole,
  CurrentUser,
  Department,
  Invite,
  LegalEmployer,
  NewUserAccount,
  UserAccount,
  Worker,
  WorkLocation,
} from "../lib/types";
import { Plus } from "lucide-react";
import { Alert, Button, Drawer, ErrorBanner, Field, PageHeader, Section, StatusBadge, Table, humanize } from "../components/ui";

const ACCESS_ROLES: AccessRole[] = [
  "owner",
  "hr_admin",
  "payroll_admin",
  "manager",
  "employee",
  "contractor",
  "accountant",
  "investigator",
];

const emptyForm: NewUserAccount = { email: "", display_name: "", roles: [], worker_id: null };

export function UsersPage() {
  const qc = useQueryClient();
  const users = useQuery({ queryKey: ["users"], queryFn: () => get<UserAccount[]>("/users") });
  const workers = useQuery({ queryKey: ["workers"], queryFn: () => get<Worker[]>("/workers") });
  const [form, setForm] = useState<NewUserAccount>(emptyForm);
  const [notice, setNotice] = useState<string | null>(null);
  const [open, setOpen] = useState(false);
  const close = () => {
    setForm(emptyForm);
    setOpen(false);
    create.reset();
  };
  const me = useQuery({ queryKey: ["me"], queryFn: () => get<CurrentUser>("/me") });
  const isOwner = me.data?.roles.includes("owner") ?? false;

  const create = useMutation({
    mutationFn: () => post<UserAccount>("/users", form),
    onSuccess: () => {
      close();
      setNotice(null);
      qc.invalidateQueries({ queryKey: ["users"] });
    },
  });
  const invite = useMutation({
    mutationFn: (u: UserAccount) => post<Invite>(`/users/${u.id}/invite`, {}),
    onSuccess: (inv) => setNotice(`Invite sent to ${inv.email}. It expires ${new Date(inv.expires_at).toLocaleString("en-US")}.`),
  });

  const err = create.error instanceof ApiError ? create.error : null;
  const toggleRole = (r: AccessRole) =>
    setForm({
      ...form,
      roles: form.roles.includes(r) ? form.roles.filter((x) => x !== r) : [...form.roles, r],
    });
  const workerName = (id: string | null) => {
    if (!id) return "—";
    const w = workers.data?.find((x) => x.id === id);
    return w ? `${w.legal_first_name} ${w.legal_last_name}` : "Linked worker";
  };

  return (
    <>
      <PageHeader
        title="Users"
        description="Login accounts and roles. Agent tokens are created by the owner from the API or the CLI."
        action={<Button icon={Plus} onClick={() => setOpen(true)}>Add user</Button>}
      />
      <ErrorBanner error={users.error ?? invite.error} />
      {notice && <Alert tone="success">{notice}</Alert>}
      <Table
        rows={users.data ?? []}
        empty="No users yet."
        columns={[
          { header: "Name", cell: (u) => u.display_name },
          { header: "Email", cell: (u) => u.email },
          { header: "Roles", cell: (u) => (u.roles.length > 0 ? u.roles.map(humanize).join(", ") : "—") },
          { header: "Worker", cell: (u) => workerName(u.worker_id) },
          { header: "Status", cell: (u) => <StatusBadge status={u.active ? "active" : "inactive"} /> },
          {
            header: "",
            cell: (u) => (
              <div className="row-actions">
                <button className="link" onClick={() => invite.mutate(u)} disabled={invite.isPending}>
                  Send invite
                </button>
              </div>
            ),
          },
        ]}
      />

      {isOwner && <ManagerScopes users={users.data ?? []} />}

      <Drawer open={open} onClose={close} title="Add user">
      <form
        className="form"
        onSubmit={(e) => {
          e.preventDefault();
          create.mutate();
        }}
      >
        {err && !err.fields.length && <ErrorBanner error={err} />}
        <Field label="Email" error={err?.field("email")}>
          <input type="email" value={form.email} onChange={(e) => setForm({ ...form, email: e.target.value })} />
        </Field>
        <Field label="Display name" error={err?.field("display_name")}>
          <input value={form.display_name} onChange={(e) => setForm({ ...form, display_name: e.target.value })} />
        </Field>
        <fieldset className="checks">
          <legend>Roles</legend>
          {ACCESS_ROLES.map((r) => (
            <label key={r} className="field">
              <input type="checkbox" checked={form.roles.includes(r)} onChange={() => toggleRole(r)} />
              <span>{humanize(r)}</span>
            </label>
          ))}
          {err?.field("roles") && <small className="error">{err.field("roles")}</small>}
        </fieldset>
        <Field label="Linked worker (optional)" error={err?.field("worker_id")}>
          <select value={form.worker_id ?? ""} onChange={(e) => setForm({ ...form, worker_id: e.target.value || null })}>
            <option value="">None</option>
            {(workers.data ?? []).map((w) => (
              <option key={w.id} value={w.id}>
                {w.legal_first_name} {w.legal_last_name}
              </option>
            ))}
          </select>
        </Field>
        <div className="form-actions">
          <button type="submit" disabled={create.isPending}>
            Add user
          </button>
          <Button variant="secondary" onClick={close}>Cancel</Button>
        </div>
      </form>
      </Drawer>
    </>
  );
}

type ScopeKind = "department" | "work_location" | "legal_employer";

/** A grant of extra workers to a manager (crates/core/src/scopes.rs UserScope). */
interface UserScope {
  id: string;
  user_id: string;
  kind: ScopeKind;
  ref_id: string;
  created_at: string;
}

const SCOPE_KINDS: { value: ScopeKind; label: string }[] = [
  { value: "department", label: "Department" },
  { value: "work_location", label: "Work location" },
  { value: "legal_employer", label: "Legal employer" },
];

/** Owner only (UsersManage): the extra workers a manager sees, beyond their reports. */
function ManagerScopes({ users }: { users: UserAccount[] }) {
  const qc = useQueryClient();
  const managers = users.filter((u) => u.roles.includes("manager"));
  const [userId, setUserId] = useState("");
  const [kind, setKind] = useState<ScopeKind>("department");
  const [refId, setRefId] = useState("");
  const departments = useQuery({ queryKey: ["departments"], queryFn: () => get<Department[]>("/departments") });
  const locations = useQuery({ queryKey: ["work-locations"], queryFn: () => get<WorkLocation[]>("/work-locations") });
  const employers = useQuery({ queryKey: ["legal-employers"], queryFn: () => get<LegalEmployer[]>("/legal-employers") });
  const scopes = useQuery({
    queryKey: ["user-scopes", userId],
    queryFn: () => get<UserScope[]>(`/users/${userId}/scopes`),
    enabled: userId !== "",
  });
  const options: { id: string; name: string }[] =
    kind === "department" ? (departments.data ?? []) : kind === "work_location" ? (locations.data ?? []) : (employers.data ?? []);
  const nameOf = (id: string) =>
    [...(departments.data ?? []), ...(locations.data ?? []), ...(employers.data ?? [])].find((x) => x.id === id)?.name ??
    "Unknown";
  const kindLabel = (k: ScopeKind) => SCOPE_KINDS.find((x) => x.value === k)?.label ?? k;

  const add = useMutation({
    mutationFn: () => post<UserScope>(`/users/${userId}/scopes`, { kind, ref_id: refId }),
    onSuccess: () => {
      setRefId("");
      qc.invalidateQueries({ queryKey: ["user-scopes", userId] });
    },
  });
  const remove = useMutation({
    mutationFn: (id: string) => api<null>("DELETE", `/user-scopes/${id}`),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["user-scopes", userId] }),
  });

  return (
    <Section title="Manager scope" description="Managers see their reports plus these.">
      <ErrorBanner error={scopes.error ?? add.error ?? remove.error} />
      <div className="toolbar">
      <Field label="Manager">
        <select
          value={userId}
          onChange={(e) => {
            setUserId(e.target.value);
            setRefId("");
          }}
        >
          <option value="">Choose a manager</option>
          {managers.map((u) => (
            <option key={u.id} value={u.id}>
              {u.display_name}
            </option>
          ))}
        </select>
      </Field>
      </div>
      {userId !== "" && (
        <>
          <Table
            rows={scopes.data ?? []}
            empty="No extra scope yet."
            columns={[
              { header: "Kind", cell: (s) => kindLabel(s.kind) },
              { header: "Name", cell: (s) => nameOf(s.ref_id) },
              {
                header: "",
                cell: (s) => (
                  <div className="row-actions">
                    <button className="link danger" onClick={() => remove.mutate(s.id)} disabled={remove.isPending}>
                      Remove
                    </button>
                  </div>
                ),
              },
            ]}
          />
          <form
            className="toolbar mt-4"
            onSubmit={(e) => {
              e.preventDefault();
              add.mutate();
            }}
          >
            <Field label="Kind">
              <select
                value={kind}
                onChange={(e) => {
                  setKind(e.target.value as ScopeKind);
                  setRefId("");
                }}
              >
                {SCOPE_KINDS.map((k) => (
                  <option key={k.value} value={k.value}>
                    {k.label}
                  </option>
                ))}
              </select>
            </Field>
            <Field label="Name">
              <select value={refId} onChange={(e) => setRefId(e.target.value)}>
                <option value="">Choose one</option>
                {options.map((o) => (
                  <option key={o.id} value={o.id}>
                    {o.name}
                  </option>
                ))}
              </select>
            </Field>
            <button type="submit" disabled={refId === "" || add.isPending}>
              Add scope
            </button>
          </form>
        </>
      )}
    </Section>
  );
}
