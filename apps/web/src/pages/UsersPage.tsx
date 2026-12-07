/** Login accounts: list, create, and send invites. Built by WP-214. */
import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ApiError, get, post } from "../lib/api";
import type { AccessRole, Invite, NewUserAccount, UserAccount, Worker } from "../lib/types";
import { ErrorBanner, Field, PageHeader, Table } from "../components/ui";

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

  const create = useMutation({
    mutationFn: () => post<UserAccount>("/users", form),
    onSuccess: () => {
      setForm(emptyForm);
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
      <PageHeader title="Users" />
      <p className="muted">
        Agent tokens are created by the owner from the API or the CLI, not on this page.
      </p>
      <ErrorBanner error={users.error ?? invite.error} />
      {notice && <div className="banner notice">{notice}</div>}
      <Table
        rows={users.data ?? []}
        empty="No users yet. Add one below."
        columns={[
          { header: "Name", cell: (u) => u.display_name },
          { header: "Email", cell: (u) => u.email },
          { header: "Roles", cell: (u) => (u.roles.length > 0 ? u.roles.join(", ") : "—") },
          { header: "Worker", cell: (u) => workerName(u.worker_id) },
          { header: "Status", cell: (u) => (u.active ? "Active" : "Inactive") },
          {
            header: "",
            cell: (u) => (
              <button className="link" onClick={() => invite.mutate(u)} disabled={invite.isPending}>
                Send invite
              </button>
            ),
          },
        ]}
      />

      <form
        className="card form"
        onSubmit={(e) => {
          e.preventDefault();
          create.mutate();
        }}
      >
        <h2>Add user</h2>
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
              <span>{r}</span>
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
        <button type="submit" disabled={create.isPending}>
          Add user
        </button>
      </form>
    </>
  );
}
