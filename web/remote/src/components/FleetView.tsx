import { useState } from "react";
import { onEachPc, type Fleet, type FleetRow, type FleetTarget } from "../fleet";
import type { RemoteManager } from "../transport";
import { Sheet } from "./Sheet";

const PROBLEMS_SHOWN = 50;
const FLEET_TIMEOUT_MS = 60_000;
const BUTTON = "min-h-11 rounded-xl border px-4 text-xs font-semibold disabled:opacity-50";

const STATE: Record<FleetRow["state"], { text: string; dot: string }> = {
  online: { text: "Online", dot: "bg-emerald-400" },
  connecting: { text: "Connecting", dot: "bg-amber-400" },
  offline: { text: "Offline", dot: "bg-zinc-500" },
  free: { text: "Free plan", dot: "bg-sky-400" },
};

const ACTIONS = {
  rejoin: { op: "rejoinCrashed", title: "Rejoin everything that crashed", ask: "Rejoin", done: "Rejoining" },
  close: { op: "instancesCloseAll", title: "Close all clients", ask: "Close", done: "Closing" },
} as const;
type Action = keyof typeof ACTIONS;

const clients = (n: number) => `${n} client${n === 1 ? "" : "s"}`;
const total = (targets: FleetTarget[]) => targets.reduce((sum, t) => sum + t.count, 0);

export function FleetView({
  fleet,
  manager,
  onOpen,
  onToast,
}: {
  fleet: Fleet;
  manager: RemoteManager;
  onOpen: (pcId: string) => void;
  onToast: (msg: string, err?: boolean) => void;
}) {
  const [asking, setAsking] = useState<Action | null>(null);
  const [busy, setBusy] = useState(false);
  const [shown, setShown] = useState(PROBLEMS_SHOWN);

  const run = async (action: Action) => {
    setAsking(null);
    setBusy(true);
    const targets = fleet[action];
    const results = await onEachPc(targets, (pcId) => manager.rpc(pcId, { op: ACTIONS[action].op }, FLEET_TIMEOUT_MS));
    setBusy(false);
    const failed = results.filter((r) => r.error);
    if (failed.length > 0) onToast(failed.map((r) => `${r.name}: ${r.error}`).join(" · "), true);
    else
      onToast(
        `${ACTIONS[action].done} ${clients(total(targets))} on ${targets.length === 1 ? targets[0].name : `${targets.length} PCs`}`,
      );
  };

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center gap-2">
        <button
          type="button"
          disabled={busy || fleet.rejoin.length === 0}
          onClick={() => setAsking("rejoin")}
          className={`${BUTTON} border-lime-400/40 bg-lime-400/10 text-lime-200`}
        >
          {fleet.rejoin.length ? `Rejoin everything that crashed (${total(fleet.rejoin)})` : "Nothing to rejoin"}
        </button>
        <button
          type="button"
          disabled={busy || fleet.close.length === 0}
          onClick={() => setAsking("close")}
          className={`${BUTTON} border-red-500/40 bg-red-500/10 text-red-300`}
        >
          {fleet.close.length ? `Close all (${total(fleet.close)})` : "Nothing to close"}
        </button>
      </div>

      <ul className="grid grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-3">
        {fleet.rows.map((row) => (
          <li key={row.pcId}>
            <button
              type="button"
              onClick={() => onOpen(row.pcId)}
              className="glass-card h-full w-full rounded-2xl p-4 text-left hover:border-lime-400/40"
            >
              <span className="flex items-center gap-2">
                <span className={`h-2 w-2 shrink-0 rounded-full ${STATE[row.state].dot}`} />
                <bdi className="min-w-0 truncate text-sm font-semibold text-white" title={row.name}>
                  {row.name}
                </bdi>
                <span className="ml-auto shrink-0 text-xs text-zinc-300">
                  {STATE[row.state].text}
                  {row.state === "online" && row.tier === "plus" && " · Plus"}
                </span>
              </span>
              {row.memUsedMb !== null || row.state === "online" ? (
                <span className="mt-2 block text-xs tabular-nums text-zinc-300">
                  <span className="block">
                    {row.inGame} in game{row.notInGame > 0 && ` · ${row.notInGame} not in game`}
                  </span>
                  <span className="block text-zinc-400">
                    CPU {row.cpuPct === null ? "—" : `${Math.round(row.cpuPct)}%`} · Memory{" "}
                    {row.memUsedMb === null || row.memTotalMb === null
                      ? "—"
                      : `${(row.memUsedMb / 1024).toFixed(1)} / ${(row.memTotalMb / 1024).toFixed(0)} GB`}
                  </span>
                </span>
              ) : (
                <span className="mt-2 block text-xs text-zinc-400">
                  {row.state === "free"
                    ? "Following several PCs at once needs Remote Plus on this PC."
                    : "No data right now."}
                </span>
              )}
            </button>
          </li>
        ))}
      </ul>

      <section className="glass-card rounded-2xl p-4">
        <h2 className="mb-2 text-sm font-semibold text-white">
          Needs attention{fleet.problems.length > 0 && ` (${fleet.problems.length})`}
        </h2>
        {fleet.problems.length === 0 ? (
          <p className="text-xs text-zinc-400">Everything looks fine.</p>
        ) : (
          <ul className="divide-y divide-white/5">
            {fleet.problems.slice(0, shown).map((p) => (
              <li key={p.key}>
                <button
                  type="button"
                  onClick={() => onOpen(p.pcId)}
                  className="flex min-h-11 w-full items-center justify-between gap-3 py-2 text-left text-xs hover:bg-white/5"
                >
                  <span className="min-w-0 break-words text-zinc-100">{p.text}</span>
                  <bdi className="max-w-[40%] shrink-0 truncate text-zinc-400" title={p.pcName}>
                    {p.pcName}
                  </bdi>
                </button>
              </li>
            ))}
          </ul>
        )}
        {fleet.problems.length > shown && (
          <button
            type="button"
            onClick={() => setShown((n) => n + PROBLEMS_SHOWN)}
            className={`${BUTTON} mt-3 w-full border-white/10 bg-white/5 text-zinc-200`}
          >
            Show more
          </button>
        )}
      </section>

      {asking && (
        <Sheet title={ACTIONS[asking].title} onClose={() => setAsking(null)}>
          <ul className="space-y-1 text-sm text-zinc-200">
            {fleet[asking].map((t) => (
              <li key={t.pcId} className="flex justify-between gap-3">
                <bdi className="min-w-0 truncate">{t.name}</bdi>
                <span className="shrink-0 tabular-nums text-zinc-400">{clients(t.count)}</span>
              </li>
            ))}
          </ul>
          <button
            type="button"
            disabled={fleet[asking].length === 0}
            onClick={() => void run(asking)}
            className={`mt-4 min-h-11 w-full rounded-xl text-sm font-semibold ${asking === "close" ? "bg-red-600 text-white" : "bg-lime-400 text-zinc-950"}`}
          >
            {ACTIONS[asking].ask} {clients(total(fleet[asking]))}
          </button>
        </Sheet>
      )}
    </div>
  );
}
