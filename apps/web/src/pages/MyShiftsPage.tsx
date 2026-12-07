/** My shifts (WP-313): upcoming shifts, drop a shift, propose a swap, the open board, my requests and swaps. */
import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { get, post } from "../lib/api";
import type { BoardItem, SessionUser, Shift, ShiftRequest, ShiftSwap, ShiftSwapInput, Uuid } from "../lib/types";
import { ErrorBanner, Field, PageHeader, Table } from "../components/ui";

/** A shift starting sooner than this cannot be dropped (the server enforces it too). */
const DROP_CUTOFF_MS = 120 * 60 * 1000;

const fmtWhen = (iso: string) =>
  new Date(iso).toLocaleString([], { weekday: "short", month: "short", day: "numeric", hour: "numeric", minute: "2-digit" });
const fmtTime = (iso: string) => new Date(iso).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });
const localDate = (d: Date) =>
  `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
const words = (s: string) => s.replace(/_/g, " ");
const short = (id: Uuid) => `Shift ${id.slice(0, 8)}`;
const canDrop = (s: Shift) => new Date(s.starts_at).getTime() - Date.now() >= DROP_CUTOFF_MS;

export function MyShiftsPage() {
  const qc = useQueryClient();
  const me = useQuery({ queryKey: ["me"], queryFn: () => get<SessionUser>("/me") });
  const mine = useQuery({
    queryKey: ["me-shifts"],
    queryFn: () => get<Shift[]>(`/me/shifts?from=${localDate(new Date())}`),
  });
  const board = useQuery({ queryKey: ["me-board"], queryFn: () => get<BoardItem[]>("/me/board") });
  const requests = useQuery({ queryKey: ["shift-requests"], queryFn: () => get<ShiftRequest[]>("/shift-requests") });
  const swaps = useQuery({ queryKey: ["shift-swaps"], queryFn: () => get<ShiftSwap[]>("/shift-swaps") });

  const act = useMutation({
    mutationFn: ({ path, body }: { path: string; body?: unknown }) => post<unknown>(path, body ?? {}),
    onSuccess: () => {
      for (const key of ["me-shifts", "me-board", "shift-requests", "shift-swaps", "me-clock"]) {
        void qc.invalidateQueries({ queryKey: [key] });
      }
    },
  });
  const run = (path: string, body?: unknown, onDone?: () => void) =>
    act.mutate({ path, body }, { onSuccess: () => onDone?.() });

  const [givenId, setGivenId] = useState("");
  const [takenId, setTakenId] = useState("");

  const workerId = me.data?.worker_id ?? null;
  const upcoming = mine.data ?? [];
  const openBoard = board.data ?? [];
  const swapTargets = openBoard.filter((b) => b.action === "take");

  // Shift details for requests and swaps, which carry only ids.
  const known = new Map<Uuid, Shift>();
  for (const s of [...upcoming, ...openBoard]) known.set(s.id, s);
  const describe = (id: Uuid) => {
    const s = known.get(id);
    return s ? fmtWhen(s.starts_at) : short(id);
  };

  const boardButtons = (b: BoardItem) => {
    if (b.action === "take" && b.drop_id) {
      return <button disabled={act.isPending} onClick={() => run(`/shift-drops/${b.drop_id}/take`)}>Take</button>;
    }
    if (b.action === "claim") {
      return <button disabled={act.isPending} onClick={() => run(`/shifts/${b.id}/claim`)}>Claim</button>;
    }
    return <button disabled={act.isPending} onClick={() => run(`/shifts/${b.id}/request`)}>Request</button>;
  };

  return (
    <div className="worker-portal">
      <PageHeader title="My shifts" />
      <ErrorBanner error={act.error ?? mine.error ?? board.error ?? requests.error ?? swaps.error} />

      <section className="card">
        <h2>Upcoming shifts</h2>
        {mine.isPending ? (
          <p className="muted">Loading…</p>
        ) : (
          <Table
            rows={upcoming}
            empty="No upcoming shifts."
            columns={[
              { header: "When", cell: (s: Shift) => fmtWhen(s.starts_at) },
              { header: "Until", cell: (s: Shift) => fmtTime(s.ends_at) },
              { header: "Unpaid break", cell: (s: Shift) => `${s.unpaid_break_minutes} min` },
              { header: "Notes", cell: (s: Shift) => s.notes ?? "" },
              {
                header: "",
                cell: (s: Shift) =>
                  canDrop(s) ? (
                    <button
                      className="link"
                      disabled={act.isPending}
                      onClick={() => {
                        if (window.confirm("Offer this shift up for someone else to take?")) {
                          run(`/shifts/${s.id}/drop`);
                        }
                      }}
                    >
                      Drop
                    </button>
                  ) : (
                    <span className="muted">Too close to drop</span>
                  ),
              },
            ]}
          />
        )}
      </section>

      <section className="card">
        <h2>Propose a swap</h2>
        <p className="muted">Swap one of your shifts with a coworker shift that is listed on the board as dropped.</p>
        <form
          className="form"
          onSubmit={(e) => {
            e.preventDefault();
            const body: ShiftSwapInput = { my_shift_id: givenId, their_shift_id: takenId };
            run("/shift-swaps", body, () => {
              setGivenId("");
              setTakenId("");
            });
          }}
        >
          <Field label="My shift">
            <select value={givenId} onChange={(e) => setGivenId(e.target.value)}>
              <option value="">Choose a shift</option>
              {upcoming.map((s) => (
                <option key={s.id} value={s.id}>
                  {fmtWhen(s.starts_at)}
                </option>
              ))}
            </select>
          </Field>
          <Field label="Coworker shift">
            <select value={takenId} onChange={(e) => setTakenId(e.target.value)}>
              <option value="">Choose a shift</option>
              {swapTargets.map((b) => (
                <option key={b.id} value={b.id}>
                  {fmtWhen(b.starts_at)}
                </option>
              ))}
            </select>
          </Field>
          {swapTargets.length === 0 && <p className="muted">No coworker shifts are available to swap right now.</p>}
          <button type="submit" disabled={act.isPending || !givenId || !takenId}>
            Propose swap
          </button>
        </form>
      </section>

      <section className="card">
        <h2>Open shifts</h2>
        {board.isPending ? (
          <p className="muted">Loading…</p>
        ) : (
          <Table
            rows={openBoard}
            empty="No open shifts on the board."
            columns={[
              { header: "When", cell: (b: BoardItem) => fmtWhen(b.starts_at) },
              { header: "Until", cell: (b: BoardItem) => fmtTime(b.ends_at) },
              { header: "Open slots", cell: (b: BoardItem) => String(b.open_slots) },
              { header: "", cell: boardButtons },
            ]}
          />
        )}
      </section>

      <section className="card">
        <h2>My requests</h2>
        <Table
          rows={requests.data ?? []}
          empty="No requests."
          columns={[
            { header: "Shift", cell: (r: ShiftRequest) => describe(r.shift_id) },
            { header: "Status", cell: (r: ShiftRequest) => words(r.status) },
            {
              header: "",
              cell: (r: ShiftRequest) =>
                r.status === "pending" ? (
                  <button className="link" disabled={act.isPending} onClick={() => run(`/shift-requests/${r.id}/withdraw`)}>
                    Withdraw
                  </button>
                ) : null,
            },
          ]}
        />
      </section>

      <section className="card">
        <h2>Swaps</h2>
        <Table
          rows={swaps.data ?? []}
          empty="No swaps."
          columns={[
            {
              header: "Swap",
              cell: (sw: ShiftSwap) => {
                const incoming = workerId !== null && sw.target_worker_id === workerId;
                const theirs = incoming ? sw.requester_shift_id : sw.target_shift_id;
                const yours = incoming ? sw.target_shift_id : sw.requester_shift_id;
                return (
                  <>
                    {describe(yours)} for {describe(theirs)}
                    <small className="muted"><br />{incoming ? "Incoming" : "Outgoing"}</small>
                  </>
                );
              },
            },
            { header: "Status", cell: (sw: ShiftSwap) => words(sw.status) },
            {
              header: "",
              cell: (sw: ShiftSwap) => {
                const incoming = workerId !== null && sw.target_worker_id === workerId;
                const outgoing = workerId !== null && sw.requester_worker_id === workerId;
                const open = sw.status === "proposed" || sw.status === "accepted";
                return (
                  <>
                    {incoming && sw.status === "proposed" && (
                      <button className="link" disabled={act.isPending} onClick={() => run(`/shift-swaps/${sw.id}/accept`)}>
                        Accept
                      </button>
                    )}
                    {(incoming || outgoing) && open && (
                      <button className="link" disabled={act.isPending} onClick={() => run(`/shift-swaps/${sw.id}/cancel`)}>
                        Cancel
                      </button>
                    )}
                  </>
                );
              },
            },
          ]}
        />
      </section>
    </div>
  );
}
