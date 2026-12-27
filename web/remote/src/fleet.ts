import { has, isFree, type PcRuntime } from "./transport";
import type { PairedPc } from "./storage";
import type { RemoteInstance, RemoteSnapshot } from "./types";

export type FleetRow = {
  pcId: string;
  name: string;
  state: "online" | "connecting" | "offline" | "free";
  inGame: number;
  notInGame: number;
  cpuPct: number | null;
  memUsedMb: number | null;
  memTotalMb: number | null;
  tier: string | null;
};

export type FleetProblem = { key: string; pcId: string; pcName: string; text: string };
export type FleetTarget = { pcId: string; name: string; count: number };
export type Fleet = { rows: FleetRow[]; problems: FleetProblem[]; rejoin: FleetTarget[]; close: FleetTarget[] };
export type FleetResult = { name: string; error: string | null };

export function accountName(snap: RemoteSnapshot, accountId: number): string {
  const a = snap.accounts.find((x) => x.id === accountId);
  return a?.alias || a?.displayName || a?.username || `Account #${accountId}`;
}

export const isActive = (i: RemoteInstance) => i.state !== "exited" || i.relaunching;

function stateOf(rt: PcRuntime | undefined): FleetRow["state"] {
  if (!rt || rt.status === "connecting") return "connecting";
  if (rt.status === "needsPlus") return "free";
  if (rt.status !== "online" || !rt.snapshot) return "offline";
  return isFree(rt) ? "free" : "online";
}

export function fleetOf(pcs: PairedPc[], runtimes: Record<string, PcRuntime>): Fleet {
  const fleet: Fleet = { rows: [], problems: [], rejoin: [], close: [] };
  for (const pc of pcs) {
    const rt = runtimes[pc.pcId];
    const state = stateOf(rt);
    const snap = rt?.status === "online" ? rt.snapshot : null;
    const active = snap?.instances.filter(isActive) ?? [];
    const inGame = active.filter((i) => i.state === "inGame" && !i.atHome).length;
    fleet.rows.push({
      pcId: pc.pcId,
      name: pc.pcName,
      state,
      inGame,
      notInGame: active.length - inGame,
      cpuPct: snap?.systemUsage?.cpuPct ?? null,
      memUsedMb: snap?.systemUsage?.memUsedMb ?? null,
      memTotalMb: snap?.systemUsage?.memTotalMb ?? null,
      tier: snap?.plus?.tier ?? null,
    });

    const problem = (key: string, text: string) =>
      fleet.problems.push({ key: `${pc.pcId}/${key}`, pcId: pc.pcId, pcName: pc.pcName, text });
    if (state === "offline") problem("offline", rt?.status === "paused" ? "Remote is paused" : "Offline");
    if (!snap) continue;
    if (snap.vaultLocked) problem("vault", "The vault is locked: nothing can launch or rejoin");
    const down = snap.instances.filter((i) => i.fallen || (i.state === "disconnected" && !i.relaunching));
    for (const i of down)
      problem(
        i.id,
        `${accountName(snap, i.accountId)}: ${i.note || (i.state === "disconnected" ? "disconnected" : "crashed")}`,
      );

    if (state !== "online" || snap.role !== "control") continue;
    const fallen = snap.instances.filter((i) => i.fallen).length;
    if (fallen > 0 && has(rt, "rejoinCrashed")) fleet.rejoin.push({ pcId: pc.pcId, name: pc.pcName, count: fallen });
    if (active.length > 0 && !snap.limited) fleet.close.push({ pcId: pc.pcId, name: pc.pcName, count: active.length });
  }
  return fleet;
}

export function onEachPc(targets: FleetTarget[], send: (pcId: string) => Promise<unknown>): Promise<FleetResult[]> {
  return Promise.all(
    targets.map(async ({ pcId, name }) => {
      try {
        await send(pcId);
        return { name, error: null };
      } catch (e) {
        return { name, error: e instanceof Error ? e.message : String(e) };
      }
    }),
  );
}
