import { accountName } from "../fleet";
import { isFree, type PcRuntime, type RemoteManager } from "../transport";
import type { RemoteAccount, RemoteInstance } from "../types";
import { previewText } from "./clientLabels";
import { ControlPad } from "./ControlPad";
import { LivePreview } from "./LivePreview";
import { ScreenshotButton } from "./Screenshot";

export function ClientInspector({
  rt,
  manager,
  inst,
  account,
  fps,
  onFps,
  onRun,
  onError,
  onClose,
}: {
  rt: PcRuntime;
  manager: RemoteManager;
  inst: RemoteInstance;
  account: RemoteAccount | undefined;
  fps: number;
  onFps: (fps: number) => void;
  onRun: (id: string, cmd: Record<string, unknown>, okMsg?: string) => Promise<void>;
  onError: (msg: string) => void;
  onClose: () => void;
}) {
  const snap = rt.snapshot!;
  const readonly = snap.role === "readonly";
  const free = isFree(rt);

  return (
    <div
      className="fixed inset-0 z-50 flex items-start justify-center overflow-y-auto bg-black/80 p-2 backdrop-blur-sm sm:items-center sm:p-4"
      onClick={onClose}
    >
      <div className="glass-card w-full max-w-3xl overflow-hidden rounded-2xl" onClick={(e) => e.stopPropagation()}>
        <div className="flex items-center justify-between border-b border-white/10 px-4 py-3">
          <div className="font-semibold text-white">
            {account?.alias || account?.username} · Live Inspector{fps ? ` (${fps} FPS)` : ""}
          </div>
          <button
            type="button"
            onClick={onClose}
            className="rounded-lg px-2 py-1 text-sm text-zinc-400 hover:bg-white/10"
          >
            ✕
          </button>
        </div>
        {readonly || free ? (
          <div className="aspect-video w-full bg-black">
            {rt.previews[inst.id]?.picture ? (
              <LivePreview
                manager={manager}
                pcId={rt.pc.pcId}
                instanceId={inst.id}
                onFps={onFps}
                aria-label="Live view"
                className="h-full w-full object-contain"
              />
            ) : (
              <div className="flex h-full items-center justify-center px-6 text-center text-sm text-zinc-500">
                {previewText(rt.previews[inst.id]?.status, rt.previewsOff, true)}
              </div>
            )}
          </div>
        ) : (
          <ControlPad
            manager={manager}
            pcId={rt.pc.pcId}
            instanceId={inst.id}
            live={!!rt.previews[inst.id]?.picture}
            onFps={onFps}
            emptyText={previewText(rt.previews[inst.id]?.status, rt.previewsOff, true)}
            onError={onError}
          />
        )}
        {free && (
          <p className="border-t border-white/10 px-4 py-2.5 text-xs text-zinc-300">
            {readonly ? "Full-quality previews need" : "Phone control and full-quality previews need"} Remote Plus. Buy
            it in RoALT on that PC.
          </p>
        )}
        <div className="flex flex-wrap items-center gap-2 border-t border-white/10 p-3.5 empty:hidden">
          <ScreenshotButton
            key={inst.id}
            manager={manager}
            rt={rt}
            instanceId={inst.id}
            account={accountName(snap, inst.accountId)}
            onError={onError}
          />
          {!readonly && (
            <>
              <button
                type="button"
                onClick={() => void onRun(inst.id, { op: "instanceShow", id: inst.id, what: "restore" })}
                className="rounded-lg border border-white/10 bg-white/5 px-3 py-1.5 text-xs text-zinc-200 hover:bg-white/10"
              >
                Restore
              </button>
              <button
                type="button"
                onClick={() => void onRun(inst.id, { op: "instanceShow", id: inst.id, what: "minimize" })}
                className="rounded-lg border border-white/10 bg-white/5 px-3 py-1.5 text-xs text-zinc-200 hover:bg-white/10"
              >
                Minimize
              </button>
              <button
                type="button"
                onClick={() => void onRun(inst.id, { op: "instanceTrim", id: inst.id }, "Trimmed memory")}
                className="rounded-lg border border-white/10 bg-white/5 px-3 py-1.5 text-xs text-zinc-200 hover:bg-white/10"
              >
                Trim RAM
              </button>
              <button
                type="button"
                onClick={() =>
                  void onRun(inst.id, { op: "instanceClose", id: inst.id, force: true }, "Force killed client")
                }
                className="ml-auto rounded-lg border border-red-500/40 bg-red-500/15 px-3 py-1.5 text-xs text-red-300 hover:bg-red-500/25"
              >
                Force kill
              </button>
            </>
          )}
        </div>
      </div>
    </div>
  );
}
