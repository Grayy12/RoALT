import { useEffect, useMemo, useRef, useState } from "react";
import { accountName, isActive } from "../fleet";
import { has, isFree, type PcRuntime, type RemoteManager } from "../transport";
import type { ClientMetrics, RemoteAccount, RemoteInstance, RemotePreviewTarget } from "../types";
import { ClientCard } from "./ClientCard";
import { ClientInspector } from "./ClientInspector";
import { LimitsModal } from "./LimitsModal";
import { useIdle } from "./useIdle";

const REJOIN = "rejoin";
const IDLE_MS = 2 * 60_000;
const TILE_FPS = 2;
const TILE_W = 240;
const MAX_TILES = 12;
const MAX_FREE_TILES = 8;

export function ClientsView({
  rt,
  manager,
  onToast,
}: {
  rt: PcRuntime;
  manager: RemoteManager;
  onToast: (msg: string, err?: boolean) => void;
}) {
  const snap = rt.snapshot!;
  const readonly = snap.role === "readonly";
  const free = isFree(rt);
  const maxTiles = free ? MAX_FREE_TILES : MAX_TILES;
  const [focusedId, setFocusedId] = useState<string | null>(null);
  const [inspectorFps, setInspectorFps] = useState(0);
  useEffect(() => setInspectorFps(0), [focusedId]);
  const [limitsInst, setLimitsInst] = useState<RemoteInstance | null>(null);
  const [visibleIds, setVisibleIds] = useState<Set<string>>(new Set());
  const [busyId, setBusyId] = useState<string | null>(null);
  const cardRefs = useRef(new Map<string, HTMLElement>());

  const activeInstances = useMemo(() => snap.instances.filter(isActive), [snap.instances]);
  const endedInstances = useMemo(() => snap.instances.filter((i) => !isActive(i)).slice(0, 12), [snap.instances]);
  const accountMap = useMemo(() => {
    const m = new Map<number, RemoteAccount>();
    for (const a of snap.accounts) m.set(a.id, a);
    return m;
  }, [snap.accounts]);
  const metricsMap = useMemo(() => {
    const m = new Map<string, ClientMetrics>();
    for (const cm of snap.metrics) m.set(cm.instanceId, cm);
    return m;
  }, [snap.metrics]);

  useEffect(() => {
    const io = new IntersectionObserver(
      (entries) => {
        setVisibleIds((prev) => {
          const next = new Set(prev);
          for (const e of entries) {
            const id = (e.target as HTMLElement).dataset.instId;
            if (!id) continue;
            if (e.isIntersecting) next.add(id);
            else next.delete(id);
          }
          return next;
        });
      },
      { rootMargin: "120px" },
    );
    for (const el of cardRefs.current.values()) io.observe(el);
    return () => io.disconnect();
  }, [activeInstances.length]);

  const idle = useIdle(IDLE_MS);
  const [pageVisible, setPageVisible] = useState(() => document.visibilityState === "visible");
  useEffect(() => {
    const onChange = () => setPageVisible(document.visibilityState === "visible");
    document.addEventListener("visibilitychange", onChange);
    return () => document.removeEventListener("visibilitychange", onChange);
  }, []);

  useEffect(() => () => manager.setPreviewTargets(rt.pc.pcId, []), [rt.pc.pcId]);

  useEffect(() => {
    if (rt.status !== "online" || rt.previewsOff || snap.windowsLocked || !pageVisible || idle) {
      manager.setPreviewTargets(rt.pc.pcId, []);
      return;
    }
    const targets: RemotePreviewTarget[] = [];
    if (focusedId && activeInstances.some((i) => i.id === focusedId)) {
      targets.push({ instanceId: focusedId, maxW: 640, fps: 30 });
    } else {
      for (const inst of activeInstances) {
        if (visibleIds.size === 0 || visibleIds.has(inst.id)) {
          targets.push({ instanceId: inst.id, maxW: TILE_W, fps: TILE_FPS });
        }
        if (targets.length >= maxTiles) break;
      }
    }
    manager.setPreviewTargets(rt.pc.pcId, targets);
  }, [
    rt.pc.pcId,
    rt.status,
    rt.previewsOff,
    snap.windowsLocked,
    pageVisible,
    idle,
    focusedId,
    maxTiles,
    activeInstances.map((i) => i.id).join(","),
    [...visibleIds].sort().join(","),
  ]);

  const run = async (id: string, cmd: Record<string, unknown>, okMsg?: string) => {
    setBusyId(id);
    try {
      await manager.rpc(rt.pc.pcId, cmd);
      if (okMsg) onToast(okMsg);
    } catch (e: unknown) {
      onToast(e instanceof Error ? e.message : String(e), true);
    } finally {
      setBusyId(null);
    }
  };

  const fallen = snap.instances.filter((i) => i.fallen).length;
  const canRejoin = !readonly && !free && fallen > 0 && has(rt, "rejoinCrashed");
  const focusedInst = focusedId ? (activeInstances.find((i) => i.id === focusedId) ?? null) : null;

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="text-sm text-zinc-400">
          <span className="font-semibold text-white">{activeInstances.length}</span> active client
          {activeInstances.length === 1 ? "" : "s"}
          {snap.systemUsage && (
            <span className="ml-3 font-mono text-xs text-zinc-400">
              PC CPU {snap.systemUsage.cpuPct != null ? `${Math.round(snap.systemUsage.cpuPct)}%` : "—"} · RAM{" "}
              {(snap.systemUsage.memUsedMb / 1024).toFixed(1)}/{(snap.systemUsage.memTotalMb / 1024).toFixed(0)} GB
            </span>
          )}
        </div>
        {canRejoin && (
          <button
            type="button"
            disabled={busyId === REJOIN}
            onClick={() => void run(REJOIN, { op: "rejoinCrashed" }, "Rejoining everything that crashed")}
            className="rounded-lg border border-lime-400/40 bg-lime-400/10 px-2.5 py-1.5 text-xs text-lime-200 hover:bg-lime-400/20 disabled:opacity-50"
          >
            Rejoin everything that crashed ({fallen})
          </button>
        )}
        {!readonly && !snap.limited && activeInstances.length > 0 && (
          <div className="flex flex-wrap gap-1.5">
            <button
              type="button"
              onClick={() => void run("all", { op: "instancesShowAll", what: "minimize" }, "Minimized all clients")}
              className="rounded-lg border border-white/10 bg-white/5 px-2.5 py-1.5 text-xs text-zinc-200 hover:bg-white/10"
            >
              Minimize all
            </button>
            <button
              type="button"
              onClick={() => void run("all", { op: "instancesShowAll", what: "restore" }, "Restored all clients")}
              className="rounded-lg border border-white/10 bg-white/5 px-2.5 py-1.5 text-xs text-zinc-200 hover:bg-white/10"
            >
              Restore all
            </button>
            <button
              type="button"
              onClick={() => void run("all", { op: "instancesTile", micro: false }, "Tiled windows")}
              className="rounded-lg border border-white/10 bg-white/5 px-2.5 py-1.5 text-xs text-zinc-200 hover:bg-white/10"
            >
              Tile grid
            </button>
            <button
              type="button"
              onClick={() => void run("all", { op: "instancesCloseAll" }, "Closing all clients")}
              className="rounded-lg border border-red-500/30 bg-red-500/10 px-2.5 py-1.5 text-xs text-red-300 hover:bg-red-500/20"
            >
              Close all
            </button>
          </div>
        )}
      </div>

      {idle && activeInstances.length > 0 && !rt.previewsOff && (
        <div className="rounded-xl border border-sky-400/30 bg-sky-400/10 px-4 py-2.5 text-xs text-sky-200">
          Live previews paused to save data. Tap anywhere to resume.
        </div>
      )}

      {activeInstances.length === 0 ? (
        <div className="glass-card rounded-2xl p-10 text-center">
          <div className="text-base font-medium text-white">No active Roblox clients</div>
          <p className="mt-1 text-sm text-zinc-400">
            Switch to the Launch tab to start one or more alt accounts on <bdi>{rt.pc.pcName}</bdi>.
          </p>
        </div>
      ) : (
        <div className="grid grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-3">
          {activeInstances.map((inst) => (
            <ClientCard
              key={inst.id}
              rt={rt}
              manager={manager}
              inst={inst}
              account={accountMap.get(inst.accountId)}
              metrics={metricsMap.get(inst.id)}
              busy={busyId === inst.id}
              cardRef={(el) => {
                if (el) cardRefs.current.set(inst.id, el);
                else cardRefs.current.delete(inst.id);
              }}
              onRun={run}
              onFocus={() => setFocusedId(inst.id)}
              onLimits={() => setLimitsInst(inst)}
            />
          ))}
        </div>
      )}

      {endedInstances.length > 0 && (
        <div className="space-y-2 pt-2">
          <div className="text-xs font-medium uppercase tracking-wider text-zinc-500">Recently ended</div>
          <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
            {endedInstances.map((inst) => {
              const name = accountName(snap, inst.accountId);
              return (
                <div
                  key={inst.id}
                  className="glass-card flex items-center justify-between gap-3 rounded-xl px-3.5 py-2.5"
                >
                  <div className="min-w-0">
                    <div className="truncate text-sm text-zinc-200">{name}</div>
                    <div className="truncate text-xs text-zinc-500">{inst.note || "Ended"}</div>
                  </div>
                  {!readonly && (
                    <button
                      type="button"
                      onClick={() => void run(inst.id, { op: "instanceRejoin", id: inst.id }, `Relaunching ${name}`)}
                      className="rounded-lg border border-white/10 bg-white/5 px-3 py-1.5 text-xs text-lime-300 hover:bg-white/10"
                    >
                      Relaunch
                    </button>
                  )}
                </div>
              );
            })}
          </div>
        </div>
      )}

      {focusedInst && (
        <ClientInspector
          rt={rt}
          manager={manager}
          inst={focusedInst}
          account={accountMap.get(focusedInst.accountId)}
          fps={inspectorFps}
          onFps={setInspectorFps}
          onRun={run}
          onError={(msg) => onToast(msg, true)}
          onClose={() => setFocusedId(null)}
        />
      )}

      {limitsInst && (
        <LimitsModal
          inst={limitsInst}
          onClose={() => setLimitsInst(null)}
          onSave={async (limits) => {
            await run(limitsInst.id, { op: "instanceSetLimits", id: limitsInst.id, limits }, "Limits updated");
            setLimitsInst(null);
          }}
        />
      )}
    </div>
  );
}
