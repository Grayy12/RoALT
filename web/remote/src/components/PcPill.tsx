import { isActive } from "../fleet";
import type { PairedPc } from "../storage";
import type { PcRuntime } from "../transport";

export function PcPill({
  pc,
  rt,
  selected,
  sameName,
  onSelect,
}: {
  pc: PairedPc;
  rt: PcRuntime | undefined;
  selected: boolean;
  sameName: boolean;
  onSelect: () => void;
}) {
  const st = rt?.status ?? "connecting";
  const count = rt?.snapshot?.instances.filter(isActive).length ?? 0;
  const liveName = rt?.snapshot?.pcName;
  const renamed = !!liveName && liveName !== pc.pcName;
  const dotCls =
    st === "online"
      ? "bg-emerald-400 shadow-[0_0_8px_rgba(52,211,153,0.7)]"
      : st === "connecting"
        ? "bg-amber-400"
        : st === "tooMany"
          ? "bg-red-500"
          : st === "tooManyTabs" || st === "deviceBusy" || st === "needsPlus"
            ? "bg-sky-400"
            : "bg-zinc-600";
  return (
    <button
      type="button"
      onClick={onSelect}
      title={renamed ? `Paired as “${pc.pcName}”. This PC now calls itself “${liveName}”.` : undefined}
      className={`flex items-center gap-2 rounded-full border px-3 py-1.5 text-xs font-medium transition ${
        selected
          ? "border-lime-400/50 bg-lime-400/15 text-white"
          : "border-white/10 bg-white/5 text-zinc-300 hover:bg-white/10"
      }`}
    >
      <span className={`h-2 w-2 rounded-full ${dotCls}`} />
      <bdi>{pc.pcName}</bdi>
      {renamed && <span className="rounded bg-amber-400/15 px-1 text-[10px] text-amber-300">renamed</span>}
      {sameName && (
        <span className="rounded bg-amber-400/15 px-1 text-[10px] text-amber-300">
          same name · <span className="font-mono">#{pc.deviceId.slice(0, 4)}</span>
        </span>
      )}
      <TierBadge tier={st === "needsPlus" ? "free" : rt?.snapshot?.plus?.tier} />
      {st === "online" && <span className="font-mono text-[10px] text-lime-300">{count}</span>}
    </button>
  );
}

function TierBadge({ tier }: { tier: string | undefined }) {
  if (tier !== "free" && tier !== "plus") return null;
  return (
    <span
      className={`rounded px-1 text-[10px] ${tier === "plus" ? "bg-lime-400/15 text-lime-300" : "bg-white/10 text-zinc-300"}`}
    >
      {tier === "plus" ? "Plus" : "Free"}
    </span>
  );
}
