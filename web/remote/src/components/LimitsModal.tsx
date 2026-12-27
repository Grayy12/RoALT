import { useState } from "react";
import type { Limits, RemoteInstance } from "../types";

export function LimitsModal({
  inst,
  onClose,
  onSave,
}: {
  inst: RemoteInstance;
  onClose: () => void;
  onSave: (l: Limits) => Promise<void>;
}) {
  const [cpuCap, setCpuCap] = useState<string>(inst.limits.cpuCap ? String(inst.limits.cpuCap) : "");
  const [eco, setEco] = useState(inst.limits.eco);
  const [trimEveryMin, setTrimEveryMin] = useState<string>(
    inst.limits.trimEveryMin == null ? "" : String(inst.limits.trimEveryMin),
  );

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/75 p-4 backdrop-blur-sm"
      onClick={onClose}
    >
      <div className="glass-card w-full max-w-sm rounded-2xl p-5" onClick={(e) => e.stopPropagation()}>
        <h3 className="text-base font-semibold text-white">Client performance limits</h3>
        <div className="mt-4 space-y-3">
          <div>
            <label className="mb-1 block text-xs text-zinc-400">CPU cap % (empty = unlimited)</label>
            <input
              type="number"
              min={1}
              max={100}
              value={cpuCap}
              onChange={(e) => setCpuCap(e.target.value)}
              placeholder="e.g. 25"
              className="w-full rounded-xl border border-white/10 bg-black/40 px-3 py-2 text-sm text-white"
            />
          </div>
          <div>
            <label className="mb-1 block text-xs text-zinc-400">
              Memory trim interval (minutes, 0 = off, empty = app default)
            </label>
            <input
              type="number"
              min={1}
              max={240}
              value={trimEveryMin}
              onChange={(e) => setTrimEveryMin(e.target.value)}
              placeholder="e.g. 15"
              className="w-full rounded-xl border border-white/10 bg-black/40 px-3 py-2 text-sm text-white"
            />
          </div>
          <label className="flex items-center justify-between rounded-xl border border-white/10 bg-black/30 px-3 py-2.5 text-sm text-zinc-200">
            <span>Windows Efficiency mode (EcoQoS)</span>
            <input
              type="checkbox"
              checked={eco}
              onChange={(e) => setEco(e.target.checked)}
              className="h-4 w-4 accent-lime-400"
            />
          </label>
        </div>
        <div className="mt-5 flex justify-end gap-2">
          <button
            type="button"
            onClick={onClose}
            className="rounded-xl border border-white/10 px-4 py-2 text-xs text-zinc-300"
          >
            Cancel
          </button>
          <button
            type="button"
            onClick={() =>
              void onSave({
                cpuCap: cpuCap ? Math.min(100, Math.max(1, Number(cpuCap))) : null,
                eco,
                trimEveryMin:
                  trimEveryMin.trim() === "" ? null : Math.min(240, Math.max(0, Math.round(Number(trimEveryMin)) || 0)),
                affinity: inst.limits.affinity,
              })
            }
            className="rounded-xl bg-lime-400 px-4 py-2 text-xs font-semibold text-zinc-950"
          >
            Apply
          </button>
        </div>
      </div>
    </div>
  );
}
