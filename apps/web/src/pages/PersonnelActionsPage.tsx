/** Personnel actions: the approval queue (approve, reject, cancel) with a status filter. Also exports the
 * action labels and per-type field rules that the worker page's request form uses (WP-112 §2). */
import { useState, type ReactNode } from "react";
import { Link } from "react-router-dom";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, get, post } from "../lib/api";
import type { ActionStatus, ActionType, ChangeField, DecisionInput, PersonnelAction, Worker } from "../lib/types";
import { ErrorBanner, Field, FilterBar, PageHeader, StatusBadge, Table, humanize } from "../components/ui";
import { workerName } from "./WorkersPage";

export const ACTION_TYPES: ActionType[] = [
  "hire",
  "rehire",
  "pay_change",
  "role_change",
  "promotion",
  "transfer",
  "manager_change",
  "type_change",
  "leave_start",
  "leave_return",
  "termination",
  "profile_change",
];

export const ACTION_LABELS: Record<ActionType, string> = {
  hire: "Hire",
  rehire: "Rehire",
  pay_change: "Pay change",
  role_change: "Role change",
  promotion: "Promotion",
  transfer: "Transfer",
  manager_change: "Manager change",
  type_change: "Type change",
  leave_start: "Leave start",
  leave_return: "Leave return",
  termination: "Termination",
  profile_change: "Profile change",
};

/** Fields each action type may set. Mirrors `allowed_change_fields` in crates/core/src/personnel_actions.rs. */
export const ALLOWED_FIELDS: Record<ActionType, ChangeField[]> = {
  hire: ["status", "start_date", "end_date", "worker_type", "legal_employer_id", "home_location_id", "department_id", "manager_id", "flsa_status", "contractor_entity", "business_name"],
  rehire: ["status", "start_date", "end_date", "worker_type", "legal_employer_id", "home_location_id", "department_id", "manager_id", "flsa_status", "contractor_entity", "business_name"],
  termination: ["status", "end_date"],
  type_change: ["worker_type", "flsa_status", "contractor_entity", "business_name", "legal_employer_id"],
  transfer: ["legal_employer_id", "home_location_id", "department_id", "manager_id"],
  manager_change: ["manager_id"],
  leave_start: ["status"],
  leave_return: ["status"],
  promotion: ["department_id", "manager_id", "flsa_status"],
  role_change: ["department_id", "manager_id", "flsa_status"],
  pay_change: ["flsa_status"],
  profile_change: ["home_location_id", "department_id", "business_name"],
};

/** Status an action type sets by default in the request form. */
export const DEFAULT_STATUS: Partial<Record<ActionType, string>> = {
  hire: "active",
  rehire: "active",
  termination: "terminated",
  leave_start: "inactive",
  leave_return: "active",
};

const STATUS_FILTERS: { value: string; label: string }[] = [
  { value: "pending", label: "Pending" },
  { value: "approved", label: "Approved" },
  { value: "applied", label: "Applied" },
  { value: "rejected", label: "Rejected" },
  { value: "cancelled", label: "Cancelled" },
  { value: "failed", label: "Failed" },
  { value: "all", label: "All" },
];

const day = (iso: string) => new Date(iso).toLocaleDateString();

/** Table of personnel actions. `worker` adds a worker column; `buttons` adds a row-actions column. */
export function ActionsTable({
  rows,
  empty,
  worker,
  buttons,
}: {
  rows: PersonnelAction[];
  empty: string;
  worker?: (a: PersonnelAction) => ReactNode;
  buttons?: (a: PersonnelAction) => ReactNode;
}) {
  const columns: { header: string; cell: (a: PersonnelAction) => ReactNode }[] = [
    ...(worker ? [{ header: "Worker", cell: worker }] : []),
    { header: "Type", cell: (a: PersonnelAction) => ACTION_LABELS[a.action_type] },
    { header: "Effective", cell: (a: PersonnelAction) => a.effective_date },
    {
      header: "Status",
      cell: (a: PersonnelAction) => (
        <>
          <StatusBadge status={a.status} />
          {a.decision_note && <small className="muted"><br />{a.decision_note}</small>}
        </>
      ),
    },
    { header: "Reason", cell: (a: PersonnelAction) => humanize(a.reason_code) },
    { header: "Requested", cell: (a: PersonnelAction) => day(a.created_at) },
    ...(buttons ? [{ header: "", cell: buttons }] : []),
  ];
  return <Table rows={rows} empty={empty} columns={columns} />;
}

export function PersonnelActionsPage() {
  const qc = useQueryClient();
  const [status, setStatus] = useState("pending");

  const params = status === "all" ? "" : `?status=${status}`;
  const list = useQuery({
    queryKey: ["personnel-actions", status],
    queryFn: () => get<PersonnelAction[]>(`/personnel-actions${params}`),
  });
  const workers = useQuery({ queryKey: ["workers"], queryFn: () => get<Worker[]>("/workers") });
  const nameOf = (id: string) => {
    const w = workers.data?.find((x) => x.id === id);
    return w ? workerName(w) : "—";
  };

  const act = useMutation({
    // `body` undefined sends no body at all (approve and cancel take none); otherwise the JSON body is sent.
    mutationFn: (req: { path: string; body?: DecisionInput }) =>
      req.body === undefined ? api<PersonnelAction>("POST", req.path) : post<PersonnelAction>(req.path, req.body),
    onSuccess: () => {
      qc.invalidateQueries({ queryKey: ["personnel-actions"] });
      qc.invalidateQueries({ queryKey: ["worker-history"] });
      qc.invalidateQueries({ queryKey: ["worker"] });
      qc.invalidateQueries({ queryKey: ["workers"] });
    },
  });

  const reject = (a: PersonnelAction) => {
    const note = window.prompt("Why is this action being rejected?");
    if (!note || note.trim() === "") return;
    act.mutate({ path: `/personnel-actions/${a.id}/reject`, body: { decision_note: note.trim() } });
  };

  const canCancel = (s: ActionStatus) => s === "pending" || s === "approved";

  return (
    <>
      <PageHeader title="Personnel actions" description="Hires, changes and terminations awaiting a decision." />
      <FilterBar>
        <Field label="Status">
          <select value={status} onChange={(e) => setStatus(e.target.value)}>
            {STATUS_FILTERS.map((s) => <option key={s.value} value={s.value}>{s.label}</option>)}
          </select>
        </Field>
      </FilterBar>
      <ErrorBanner error={list.error ?? act.error} />
      <ActionsTable
        rows={list.data ?? []}
        empty="No personnel actions match this filter."
        worker={(a) => <Link to={`/workers/${a.worker_id}`}>{nameOf(a.worker_id)}</Link>}
        buttons={(a) => (
          <div className="row-actions">
            {a.status === "pending" && (
              <>
                <button className="link" onClick={() => act.mutate({ path: `/personnel-actions/${a.id}/approve` })}>Approve</button>
                <button className="link" onClick={() => reject(a)}>Reject</button>
              </>
            )}
            {canCancel(a.status) && (
              <button className="link" onClick={() => act.mutate({ path: `/personnel-actions/${a.id}/cancel` })}>Cancel</button>
            )}
          </div>
        )}
      />
    </>
  );
}
