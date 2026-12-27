import type { PcRuntime } from "../transport";

export function PcStatusCard({ rt, onForget, onWatch }: { rt: PcRuntime; onForget: () => void; onWatch: () => void }) {
  if (rt.status === "tooMany")
    return (
      <div className="glass-card mx-auto max-w-md rounded-2xl p-8 text-center">
        <div className="text-base font-semibold text-red-300">Too many PCs on this relay</div>
        <p className="mt-1.5 text-sm text-zinc-400">
          One browser can follow up to 16 PCs on the same relay. Forget a PC you no longer use, then reload this page.
        </p>
        <button
          type="button"
          onClick={onForget}
          className="mt-5 rounded-xl border border-white/10 px-4 py-2 text-xs text-zinc-400 hover:text-red-300"
        >
          Forget this PC
        </button>
      </div>
    );
  if (rt.status === "tooManyTabs")
    return (
      <div className="glass-card mx-auto max-w-md rounded-2xl p-8 text-center">
        <div className="text-base font-semibold text-white">
          <bdi>{rt.pc.pcName}</bdi> is open in 3 other tabs
        </div>
        <p className="mt-1.5 text-sm text-zinc-400">
          This browser can follow one PC from 3 tabs at a time. This tab connects as soon as you close one of the
          others.
        </p>
      </div>
    );
  if (rt.status === "needsPlus")
    return (
      <div className="glass-card mx-auto max-w-md rounded-2xl p-8 text-center">
        <div className="text-base font-semibold text-white">Free plan: one PC at a time</div>
        <p className="mt-1.5 text-sm text-zinc-400">
          Watch <bdi>{rt.pc.pcName}</bdi> instead of the PC you have open now, or buy Remote Plus in RoALT on that PC to
          follow several at once.
        </p>
        <button
          type="button"
          onClick={onWatch}
          className="mt-5 rounded-xl bg-lime-400 px-4 py-2 text-xs font-semibold text-zinc-950"
        >
          Watch this PC
        </button>
      </div>
    );
  if (rt.status === "paused")
    return (
      <div className="glass-card mx-auto max-w-md rounded-2xl p-8 text-center">
        <div className="text-base font-semibold text-white">
          <bdi>{rt.pc.pcName}</bdi> paused Remote
        </div>
        <p className="mt-1.5 text-sm text-zinc-400">
          This page connects again once Remote is resumed in RoALT on that PC.
        </p>
        <button
          type="button"
          onClick={onForget}
          className="mt-5 rounded-xl border border-white/10 px-4 py-2 text-xs text-zinc-400 hover:text-red-300"
        >
          Forget this PC
        </button>
      </div>
    );
  if (rt.status === "deviceBusy")
    return (
      <div className="glass-card mx-auto max-w-md rounded-2xl p-8 text-center">
        <div className="text-base font-semibold text-white">Too many sessions for this device</div>
        <p className="mt-1.5 text-sm text-zinc-400">
          This browser already has 3 sessions open on <bdi>{rt.pc.pcName}</bdi>. This one connects as soon as one of
          them ends.
        </p>
        <button
          type="button"
          onClick={onForget}
          className="mt-5 rounded-xl border border-white/10 px-4 py-2 text-xs text-zinc-400 hover:text-red-300"
        >
          Forget this PC
        </button>
      </div>
    );
  return (
    <div className="glass-card mx-auto max-w-md rounded-2xl p-8 text-center">
      <div className="text-base font-semibold text-white">
        {rt.status === "connecting" ? `Connecting to ${rt.pc.pcName}…` : `${rt.pc.pcName} is offline`}
      </div>
      {rt.problem && <p className="mt-1.5 text-sm text-amber-300">{rt.problem}</p>}
      <p className="mt-1.5 text-sm text-zinc-400">
        Make sure RoALT is running on your Windows PC and Remote Dashboard is enabled in Settings → Remote. If you
        revoked this browser in RoALT, forget this PC here and pair it again.
      </p>
      <button
        type="button"
        onClick={onForget}
        className="mt-5 rounded-xl border border-white/10 px-4 py-2 text-xs text-zinc-400 hover:text-red-300"
      >
        Forget this PC
      </button>
    </div>
  );
}
