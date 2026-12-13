/** Training (WP-504): the training and certification catalogue (create, edit, recurrence, required roles), assignments
 * to workers, and the list of completions that expire soon. Writes need `TrainingManage` (owner and HR admin). */
import { useState } from "react";
import { Link } from "react-router-dom";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { get, patch, post } from "../lib/api";
import type {
  AccessRole,
  CurrentUser,
  JobRole,
  NewTrainingAssignment,
  NewTrainingItem,
  TrainingAssignment,
  TrainingItem,
  TrainingItemKind,
  TrainingRecord,
  UpdateTrainingItem,
  Worker,
} from "../lib/types";
import { Plus, UserPlus } from "lucide-react";
import { Button, Drawer, ErrorBanner, Field, PageHeader, StatusBadge, Table, Tabs } from "../components/ui";
import { errorText, useCurrentUser } from "../components/TimeOffPanel";
import { workerName } from "./WorkersPage";

const MANAGE_ROLES: AccessRole[] = ["owner", "hr_admin"];
const EXPIRING_WINDOW_DAYS = 30;

const KIND_LABELS: Record<TrainingItemKind, string> = {
  training: "Training",
  certification: "Certification",
};

const emptyItem = {
  name: "",
  kind: "training" as TrainingItemKind,
  description: "",
  validDays: "",
  roleIds: [] as string[],
  active: true,
};

const canManageOf = (u: CurrentUser | undefined) => !!u && u.roles.some((r) => MANAGE_ROLES.includes(r));

export function TrainingPage() {
  const qc = useQueryClient();
  const me = useCurrentUser();
  const items = useQuery({ queryKey: ["training-items"], queryFn: () => get<TrainingItem[]>("/training-items") });
  const roles = useQuery({ queryKey: ["job-roles"], queryFn: () => get<JobRole[]>("/job-roles?include_inactive=true") });
  const workers = useQuery({ queryKey: ["workers"], queryFn: () => get<Worker[]>("/workers") });
  const assignments = useQuery({
    queryKey: ["training-assignments"],
    queryFn: () => get<TrainingAssignment[]>("/training-assignments?status=open"),
  });
  const expiring = useQuery({
    queryKey: ["training-expiring", EXPIRING_WINDOW_DAYS],
    queryFn: () => get<TrainingRecord[]>(`/training/expiring?within_days=${EXPIRING_WINDOW_DAYS}`),
  });

  const canManage = canManageOf(me.data);
  const [editingId, setEditingId] = useState<string | null>(null);
  const [item, setItem] = useState(emptyItem);
  const [assignWorker, setAssignWorker] = useState("");
  const [assignItem, setAssignItem] = useState("");
  const [assignDue, setAssignDue] = useState("");
  const [tab, setTab] = useState<"items" | "assignments" | "expiring">("items");
  const [itemOpen, setItemOpen] = useState(false);
  const [assignOpen, setAssignOpen] = useState(false);

  const nameOf = (id: string) => items.data?.find((i) => i.id === id)?.name ?? id;
  const roleName = (id: string) => roles.data?.find((r) => r.id === id)?.name ?? id;
  const workerOf = (id: string) => {
    const w = workers.data?.find((x) => x.id === id);
    return w ? workerName(w) : id;
  };

  const resetItem = () => {
    setEditingId(null);
    setItem(emptyItem);
    setItemOpen(false);
  };
  const cancelItem = () => {
    resetItem();
    saveItem.reset();
  };
  const startNew = () => {
    setEditingId(null);
    setItem(emptyItem);
    setItemOpen(true);
  };
  const closeAssign = () => {
    setAssignOpen(false);
    setAssignWorker("");
    setAssignItem("");
    setAssignDue("");
    assign.reset();
  };

  const saveItem = useMutation({
    mutationFn: (): Promise<TrainingItem> => {
      const description = item.description.trim() === "" ? null : item.description.trim();
      const days = item.validDays.trim() === "" ? null : Number(item.validDays);
      if (editingId) {
        const body: UpdateTrainingItem = {
          name: item.name.trim(),
          kind: item.kind,
          description,
          valid_for_days: days,
          required_for_role_ids: item.roleIds,
          active: item.active,
        };
        return patch<TrainingItem>(`/training-items/${editingId}`, body);
      }
      const body: NewTrainingItem = {
        name: item.name.trim(),
        kind: item.kind,
        description,
        valid_for_days: days,
        required_for_role_ids: item.roleIds,
      };
      return post<TrainingItem>("/training-items", body);
    },
    onSuccess: () => {
      resetItem();
      qc.invalidateQueries({ queryKey: ["training-items"] });
      qc.invalidateQueries({ queryKey: ["training-expiring"] });
    },
  });

  const assign = useMutation({
    mutationFn: (body: NewTrainingAssignment) => post<TrainingAssignment>("/training-assignments", body),
    onSuccess: () => {
      setAssignWorker("");
      setAssignItem("");
      setAssignDue("");
      setAssignOpen(false);
      qc.invalidateQueries({ queryKey: ["training-assignments"] });
    },
  });

  const startEdit = (i: TrainingItem) => {
    setEditingId(i.id);
    setItem({
      name: i.name,
      kind: i.kind,
      description: i.description ?? "",
      validDays: i.valid_for_days === null ? "" : String(i.valid_for_days),
      roleIds: i.required_for_role_ids,
      active: i.active,
    });
    setItemOpen(true);
  };

  const days = item.validDays.trim() === "" ? null : Number(item.validDays);
  const daysValid = days === null || (Number.isInteger(days) && days >= 1 && days <= 36500);
  const itemValid = item.name.trim() !== "" && daysValid;
  const failure = items.error ?? assignments.error ?? expiring.error;

  return (
    <>
      <PageHeader
        title="Training"
        description="Courses and certifications, who must take them, and what expires soon."
        action={
          canManage && (
            <>
              <Button variant="secondary" icon={UserPlus} onClick={() => setAssignOpen(true)}>Assign training</Button>
              <Button icon={Plus} onClick={startNew}>Add item</Button>
            </>
          )
        }
      />
      <ErrorBanner error={failure ? errorText(failure) : null} />

      <Tabs
        value={tab}
        onChange={setTab}
        tabs={[
          { key: "items", label: "Catalogue", count: items.data?.length },
          { key: "assignments", label: "Open assignments", count: assignments.data?.length },
          { key: "expiring", label: `Expiring in ${EXPIRING_WINDOW_DAYS} days`, count: expiring.data?.length },
        ]}
      />

      {tab === "items" && (
        <Table
          rows={items.data ?? []}
          empty="No training items yet."
          columns={[
            { header: "Name", cell: (i: TrainingItem) => i.name },
            { header: "Kind", cell: (i: TrainingItem) => KIND_LABELS[i.kind] },
            { header: "Recurrence", cell: (i: TrainingItem) => (i.valid_for_days === null ? "Never expires" : `Every ${i.valid_for_days} days`) },
            {
              header: "Required for",
              cell: (i: TrainingItem) =>
                i.required_for_role_ids.length === 0 ? <span className="subtle">No roles</span> : i.required_for_role_ids.map(roleName).join(", "),
            },
            { header: "Status", cell: (i: TrainingItem) => <StatusBadge status={i.active ? "active" : "inactive"} /> },
            ...(canManage
              ? [
                  {
                    header: "",
                    cell: (i: TrainingItem) => (
                      <div className="row-actions">
                        <button className="link" onClick={() => startEdit(i)}>Edit</button>
                      </div>
                    ),
                  },
                ]
              : []),
          ]}
        />
      )}

      {tab === "assignments" && (
        <Table
          rows={assignments.data ?? []}
          empty="No open assignments."
          columns={[
            { header: "Worker", cell: (a: TrainingAssignment) => <Link to={`/workers/${a.worker_id}`}>{workerOf(a.worker_id)}</Link> },
            { header: "Item", cell: (a: TrainingAssignment) => nameOf(a.item_id) },
            { header: "Due", cell: (a: TrainingAssignment) => a.due_on },
          ]}
        />
      )}

      {tab === "expiring" && (
        <Table
          rows={expiring.data ?? []}
          empty="Nothing expires in the next 30 days."
          columns={[
            { header: "Worker", cell: (r: TrainingRecord) => <Link to={`/workers/${r.worker_id}`}>{workerOf(r.worker_id)}</Link> },
            { header: "Item", cell: (r: TrainingRecord) => nameOf(r.item_id) },
            { header: "Expires", cell: (r: TrainingRecord) => r.expires_on ?? "—" },
          ]}
        />
      )}

      {canManage && (
        <Drawer open={itemOpen} onClose={cancelItem} title={editingId ? "Edit item" : "Add training item"}>
          <form className="form" onSubmit={(e) => { e.preventDefault(); if (itemValid) saveItem.mutate(); }}>
            <ErrorBanner error={saveItem.error ? errorText(saveItem.error) : null} />
            <div className="row">
              <Field label="Name">
                <input value={item.name} onChange={(e) => setItem({ ...item, name: e.target.value })} />
              </Field>
              <Field label="Kind">
                <select value={item.kind} onChange={(e) => setItem({ ...item, kind: e.target.value as TrainingItemKind })}>
                  <option value="training">Training</option>
                  <option value="certification">Certification</option>
                </select>
              </Field>
            </div>
            <Field label="Valid for (days)" hint="Leave blank if it never expires." error={daysValid ? undefined : "Must be between 1 and 36500 days."}>
              <input type="number" min={1} max={36500} value={item.validDays} onChange={(e) => setItem({ ...item, validDays: e.target.value })} />
            </Field>
            {editingId && (
              <label className="field check">
                <input type="checkbox" checked={item.active} onChange={(e) => setItem({ ...item, active: e.target.checked })} />
                <span>Active</span>
              </label>
            )}
            <Field label="Description">
              <textarea rows={2} value={item.description} onChange={(e) => setItem({ ...item, description: e.target.value })} />
            </Field>
            <fieldset className="checks">
              <legend>Required for job roles</legend>
              {(roles.data ?? []).map((r) => (
                <label key={r.id} className="field check">
                  <input
                    type="checkbox"
                    checked={item.roleIds.includes(r.id)}
                    onChange={(e) =>
                      setItem({
                        ...item,
                        roleIds: e.target.checked ? [...item.roleIds, r.id] : item.roleIds.filter((x) => x !== r.id),
                      })
                    }
                  />
                  <span>{r.name}{r.active ? "" : " (inactive)"}</span>
                </label>
              ))}
            </fieldset>
            <div className="form-actions">
              <button type="submit" disabled={saveItem.isPending || !itemValid}>{editingId ? "Save item" : "Create item"}</button>
              <Button variant="secondary" onClick={cancelItem}>Cancel</Button>
            </div>
          </form>
        </Drawer>
      )}

      {canManage && (
        <Drawer open={assignOpen} onClose={closeAssign} title="Assign training">
          <form
            className="form"
            onSubmit={(e) => {
              e.preventDefault();
              if (assignWorker === "" || assignItem === "" || assignDue === "") return;
              assign.mutate({ worker_id: assignWorker, item_id: assignItem, due_on: assignDue });
            }}
          >
            <ErrorBanner error={assign.error ? errorText(assign.error) : null} />
            <Field label="Worker">
              <select value={assignWorker} onChange={(e) => setAssignWorker(e.target.value)}>
                <option value="">Choose a worker</option>
                {(workers.data ?? []).map((w) => <option key={w.id} value={w.id}>{workerName(w)}</option>)}
              </select>
            </Field>
            <Field label="Item">
              <select value={assignItem} onChange={(e) => setAssignItem(e.target.value)}>
                <option value="">Choose an item</option>
                {(items.data ?? []).filter((i) => i.active).map((i) => <option key={i.id} value={i.id}>{i.name}</option>)}
              </select>
            </Field>
            <Field label="Due on">
              <input type="date" value={assignDue} onChange={(e) => setAssignDue(e.target.value)} />
            </Field>
            <div className="form-actions">
              <button type="submit" disabled={assign.isPending || assignWorker === "" || assignItem === "" || assignDue === ""}>Assign</button>
              <Button variant="secondary" onClick={closeAssign}>Cancel</Button>
            </div>
          </form>
        </Drawer>
      )}
    </>
  );
}
