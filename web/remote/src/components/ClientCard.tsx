import type { RefCallback } from "react";
import { accountName } from "../fleet";
import type { PcRuntime, RemoteManager } from "../transport";
import type { ClientMetrics, RemoteAccount, RemoteInstance } from "../types";
import { fmtUptime, nextText, previewText, stateBadge } from "./clientLabels";
import { LivePreview } from "./LivePreview";

export function ClientCard({
  rt,
  manager,
  inst,
  account,
  metrics,
  busy,
  cardRef,
  onRun,
  onFocus,
  onLimits,
}: {
  rt: PcRuntime;
  manager: RemoteManager;
  inst: RemoteInstance;
  account: RemoteAccount | undefined;
  metrics: ClientMetrics | undefined;
  busy: boolean;
  cardRef: RefCallback<HTMLElement>;
  onRun: (id: string, cmd: Record<string, unknown>, okMsg?: string) => Promise<void>;
  onFocus: () => void;
  onLimits: () => void;
}) {
  const snap = rt.snapshot!;
  const prev = rt.previews[inst.id];
  const badge = stateBadge(inst);
  const name = accountName(snap, inst.accountId);

  return (
    <div data-inst-id={inst.id} ref={cardRef} className="glass-card flex flex-col overflow-hidden rounded-2xl">
      <button
        type="button"
        onClick={onFocus}
        className="group relative aspect-video w-full overflow-hidden bg-zinc-950 text-left"
      >
        {prev?.picture && !snap.windowsLocked ? (
          <LivePreview
            manager={manager}
            pcId={rt.pc.pcId}
            instanceId={inst.id}
            aria-label={name}
            className="h-full w-full object-cover transition group-hover:scale-[1.02]"
          />
        ) : (
          <div className="flex h-full w-full flex-col items-center justify-center gap-1 px-4 text-center text-xs text-zinc-500">
            <span>{snap.windowsLocked ? "PC locked — preview paused" : previewText(prev?.status, rt.previewsOff)}</span>
          </div>
        )}
        <div className="absolute left-2.5 top-2.5 flex items-center gap-1.5">
          <span className={`rounded-full border px-2 py-0.5 text-[11px] font-medium backdrop-blur ${badge.cls}`}>
            {badge.label}
          </span>
          {inst.antiAfk && (
            <span className="rounded-full border border-lime-400/30 bg-lime-400/15 px-2 py-0.5 text-[10px] font-medium text-lime-300 backdrop-blur">
              AFK
            </span>
          )}
        </div>
        <div className="absolute bottom-2 right-2 rounded bg-black/70 px-1.5 py-0.5 font-mono text-[10px] text-zinc-300">
          {[fmtUptime(inst.startedAt, inst.endedAt), nextText(inst)].filter(Boolean).join(" · ")}
        </div>
      </button>

      <div className="flex flex-1 flex-col gap-2.5 p-3.5">
        <div className="flex items-start justify-between gap-2">
          <div className="min-w-0">
            <div className="truncate text-sm font-semibold text-white">{name}</div>
            <div className="truncate text-xs text-zinc-400">
              @{account?.username ?? "—"}
              {inst.placeId ? ` · Place ${inst.placeId}` : ""}
            </div>
          </div>
          {metrics && (
            <div className="text-right font-mono text-[11px] text-zinc-400">
              {metrics.cpuPct != null && <div>{metrics.cpuPct.toFixed(0)}% CPU</div>}
              <div>{Math.round(metrics.memoryMb)} MB</div>
            </div>
          )}
        </div>

        {inst.note && (
          <div className="rounded-lg bg-amber-500/10 px-2.5 py-1.5 text-xs text-amber-200">{inst.note}</div>
        )}

        {snap.role !== "readonly" && (
          <div className="mt-auto flex flex-wrap gap-1.5 pt-1">
            <button
              type="button"
              disabled={busy}
              onClick={() => void onRun(inst.id, { op: "instanceRejoin", id: inst.id }, `Rejoining ${name}`)}
              className="rounded-lg border border-white/10 bg-white/5 px-2.5 py-1.5 text-xs text-zinc-200 hover:bg-white/10"
            >
              Rejoin
            </button>
            <button
              type="button"
              disabled={busy}
              onClick={() =>
                void onRun(
                  inst.id,
                  { op: "instanceSetAntiAfk", id: inst.id, enabled: !inst.antiAfk },
                  `Anti-AFK ${inst.antiAfk ? "off" : "on"}`,
                )
              }
              className={`rounded-lg border px-2.5 py-1.5 text-xs ${
                inst.antiAfk
                  ? "border-lime-400/30 bg-lime-400/10 text-lime-300"
                  : "border-white/10 bg-white/5 text-zinc-300"
              }`}
            >
              AFK {inst.antiAfk ? "On" : "Off"}
            </button>
            <button
              type="button"
              onClick={onLimits}
              className="rounded-lg border border-white/10 bg-white/5 px-2.5 py-1.5 text-xs text-zinc-200 hover:bg-white/10"
            >
              Limits
            </button>
            <button
              type="button"
              disabled={busy}
              onClick={() => void onRun(inst.id, { op: "instanceShow", id: inst.id, what: "focus" }, "Focused window")}
              className="rounded-lg border border-white/10 bg-white/5 px-2.5 py-1.5 text-xs text-zinc-200 hover:bg-white/10"
            >
              Focus
            </button>
            <button
              type="button"
              disabled={busy}
              onClick={() => void onRun(inst.id, { op: "instanceClose", id: inst.id, force: false }, `Closing ${name}`)}
              className="ml-auto rounded-lg border border-red-500/30 bg-red-500/10 px-2.5 py-1.5 text-xs text-red-300 hover:bg-red-500/20"
            >
              Close
            </button>
          </div>
        )}
      </div>
    </div>
  );
}
