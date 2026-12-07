/** My shifts (WP-313, WP-315): upcoming shifts, offers, my drops, drop a shift, propose a swap, the open board,
 * my requests and swaps. Times show in each shift's location time zone. */
import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { get, post } from "../lib/api";
import type {
  BoardItem,
  MyOffer,
  MyShift,
  SessionUser,
  ShiftDrop,
  ShiftRequest,
  ShiftSwap,
  ShiftSwapInput,
  SwapCandidate,
  Uuid,
} from "../lib/types";
import { ErrorBanner, Field, PageHeader, Table } from "../components/ui";
import { timeInZone } from "../components/ShiftForm";

/** A shift starting sooner than this cannot be dropped (the server enforces it too). */
const DROP_CUTOFF_MS = 120 * 60 * 1000;

/** "Mon, Jan 5, 2:00 PM EST" for a shift start in its location's time zone. */
const fmtWhen = (iso: string, tz: string) =>
  new Intl.DateTimeFormat("en-US", {
    timeZone: tz,
    weekday: "short",
    month: "short",
    day: "numeric",
    hour: "numeric",
    minute: "2-digit",
    timeZoneName: "short",
  }).format(new Date(iso));
const localDate = (d: Date) =>
  `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
const words = (s: string) => s.replace(/_/g, " ");
const short = (id: Uuid) => `Shift ${id.slice(0, 8)}`;
const canDrop = (s: MyShift) => new Date(s.starts_at).getTime() - Date.now() >= DROP_CUTOFF_MS;

export function MyShiftsPage() {
  const qc = useQueryClient();
  const me = useQuery({ queryKey: ["me"], queryFn: () => get<SessionUser>("/me") });
  const mine = useQuery({
    queryKey: ["me-shifts"],
    queryFn: () => get<MyShift[]>(`/me/shifts?from=${localDate(new Date())}`),
  });
  const board = useQuery({ queryKey: ["me-board"], queryFn: () => get<BoardItem[]>("/me/board") });
  const offers = useQuery({ queryKey: ["me-offers"], queryFn: () => get<MyOffer[]>("/me/offers") });
  const drops = useQuery({ queryKey: ["me-drops"], queryFn: () => get<ShiftDrop[]>("/me/drops") });
  const requests = useQuery({ queryKey: ["shift-requests"], queryFn: () => get<ShiftRequest[]>("/shift-requests") });
  const swaps = useQuery({ queryKey: ["shift-swaps"], queryFn: () => get<ShiftSwap[]>("/shift-swaps") });

  const [givenId, setGivenId] = useState("");
  const [takenId, setTakenId] = useState("");

  const candidates = useQuery({
    queryKey: ["swap-candidates", givenId],
    queryFn: () => get<SwapCandidate[]>(`/me/swap-candidates?my_shift_id=${givenId}`),
    enabled: givenId !== "",
  });

  const act = useMutation({
    mutationFn: ({ path, body }: { path: string; body?: unknown }) => post<unknown>(path, body ?? {}),
    onSuccess: () => {
      for (const key of [
        "me-shifts",
        "me-board",
        "me-offers",
        "me-drops",
        "swap-candidates",
        "shift-requests",
        "shift-swaps",
        "me-clock",
      ]) {
        void qc.invalidateQueries({ queryKey: [key] });
      }
    },
  });
  const run = (path: string, body?: unknown, onDone?: () => void) =>
    act.mutate({ path, body }, { onSuccess: () => onDone?.() });

  const workerId = me.data?.worker_id ?? null;
  const upcoming = mine.data ?? [];
  const openBoard = board.data ?? [];
  const offerList = offers.data ?? [];
  const dropList = drops.data ?? [];
  const swapTargets = candidates.data ?? [];

  // Shift details for requests, swaps and drops, which carry only ids.
  const known = new Map<Uuid, MyShift>();
  for (const s of [...upcoming, ...openBoard, ...offerList]) known.set(s.id, s);
  const describe = (id: Uuid) => {
    const s = known.get(id);
    return s ? fmtWhen(s.starts_at, s.location_time_zone) : short(id);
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
      <ErrorBanner
        error={
          act.error ??
          mine.error ??
          board.error ??
          offers.error ??
          drops.error ??
          requests.error ??
          swaps.error ??
          candidates.error
        }
      />

      <section className="card">
        <h2>Upcoming shifts</h2>
        {mine.isPending ? (
          <p className="muted">Loading…</p>
        ) : (
          <Table
            rows={upcoming}
            empty="No upcoming shifts."
            columns={[
              { header: "When", cell: (s: MyShift) => fmtWhen(s.starts_at, s.location_time_zone) },
              { header: "Until", cell: (s: MyShift) => timeInZone(s.ends_at, s.location_time_zone) },
              { header: "Role", cell: (s: MyShift) => s.role_name },
              { header: "Location", cell: (s: MyShift) => s.location_name },
              { header: "Event", cell: (s: MyShift) => s.event_name ?? "" },
              { header: "Unpaid break", cell: (s: MyShift) => `${s.unpaid_break_minutes} min` },
              { header: "Notes", cell: (s: MyShift) => s.notes ?? "" },
              {
                header: "",
                cell: (s: MyShift) =>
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
        <h2>Offers</h2>
        <p className="muted">Shifts a manager has offered to you. Accept or decline each one.</p>
        <Table
          rows={offerList}
          empty="No offers."
          columns={[
            { header: "When", cell: (o: MyOffer) => fmtWhen(o.starts_at, o.location_time_zone) },
            { header: "Until", cell: (o: MyOffer) => timeInZone(o.ends_at, o.location_time_zone) },
            { header: "Role", cell: (o: MyOffer) => o.role_name },
            { header: "Location", cell: (o: MyOffer) => o.location_name },
            {
              header: "",
              cell: (o: MyOffer) => (
                <>
                  <button className="link" disabled={act.isPending} onClick={() => run(`/shifts/${o.id}/offer/accept`)}>
                    Accept
                  </button>{" "}
                  <button className="link" disabled={act.isPending} onClick={() => run(`/shifts/${o.id}/offer/decline`)}>
                    Decline
                  </button>
                </>
              ),
            },
          ]}
        />
      </section>

      <section className="card">
        <h2>My drops</h2>
        <p className="muted">Shifts you offered up. They stay yours until someone takes them.</p>
        <Table
          rows={dropList}
          empty="No drops."
          columns={[
            { header: "Shift", cell: (d: ShiftDrop) => describe(d.shift_id) },
            { header: "Status", cell: (d: ShiftDrop) => words(d.status) },
            {
              header: "",
              cell: (d: ShiftDrop) =>
                d.status === "open" ? (
                  <button className="link" disabled={act.isPending} onClick={() => run(`/shift-drops/${d.id}/cancel`)}>
                    Cancel
                  </button>
                ) : null,
            },
          ]}
        />
      </section>

      <section className="card">
        <h2>Propose a swap</h2>
        <p className="muted">Swap one of your shifts with a coworker shift.</p>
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
            <select
              value={givenId}
              onChange={(e) => {
                setGivenId(e.target.value);
                setTakenId("");
              }}
            >
              <option value="">Choose a shift</option>
              {upcoming.map((s) => (
                <option key={s.id} value={s.id}>
                  {fmtWhen(s.starts_at, s.location_time_zone)} · {s.role_name}
                </option>
              ))}
            </select>
          </Field>
          <Field label="Coworker shift">
            <select value={takenId} onChange={(e) => setTakenId(e.target.value)} disabled={givenId === ""}>
              <option value="">Choose a shift</option>
              {swapTargets.map((c) => (
                <option key={c.id} value={c.id}>
                  {fmtWhen(c.starts_at, c.location_time_zone)} · {c.role_name} · {c.worker_first_name}
                </option>
              ))}
            </select>
          </Field>
          {givenId !== "" && swapTargets.length === 0 && !candidates.isPending && (
            <p className="muted">No coworker shifts are available to swap with this one.</p>
          )}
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
              { header: "When", cell: (b: BoardItem) => fmtWhen(b.starts_at, b.location_time_zone) },
              { header: "Until", cell: (b: BoardItem) => timeInZone(b.ends_at, b.location_time_zone) },
              { header: "Role", cell: (b: BoardItem) => b.role_name },
              { header: "Location", cell: (b: BoardItem) => b.location_name },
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
