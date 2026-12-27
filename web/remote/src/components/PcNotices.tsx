import { alertsBlockerHere } from "../push";
import type { PcRuntime } from "../transport";

export function PcNotices({
  rt,
  alertsOn,
  alertsBusy,
  onAlertsChange,
}: {
  rt: PcRuntime;
  alertsOn: boolean;
  alertsBusy: boolean;
  onAlertsChange: (on: boolean) => void;
}) {
  const snap = rt.snapshot!;
  return (
    <>
      {snap.plus?.tier === "grace" && snap.plus.until && (
        <div className="rounded-xl border border-lime-400/20 bg-lime-400/5 px-4 py-2 text-xs text-zinc-200">
          Remote Plus is free for everyone until{" "}
          {new Date(snap.plus.until).toLocaleDateString(undefined, {
            day: "numeric",
            month: "long",
            year: "numeric",
          })}
          .
        </div>
      )}
      {rt.problem && (
        <div className="rounded-xl border border-amber-400/30 bg-amber-400/10 px-4 py-2.5 text-xs text-amber-200">
          {rt.problem}
        </div>
      )}
      {rt.lastNotice?.error && (
        <div className="line-clamp-3 break-words rounded-xl border border-amber-400/30 bg-amber-400/10 px-4 py-2.5 text-xs text-amber-200">
          {rt.lastNotice.message}
        </div>
      )}
      {snap.windowsLocked && (
        <div className="rounded-xl border border-amber-400/30 bg-amber-400/10 px-4 py-2.5 text-xs text-amber-200">
          <strong>Windows is locked</strong> — management commands still work, but Windows pauses live previews while
          locked. Turn off your monitor instead of locking for live view.
        </div>
      )}
      {snap.vaultLocked && (
        <div className="rounded-xl border border-sky-400/30 bg-sky-400/10 px-4 py-2.5 text-xs text-sky-200">
          <strong>
            Vault is locked on <bdi>{rt.pc.pcName}</bdi>
          </strong>{" "}
          — monitoring and closing clients still work, but launching or rejoining requires unlocking RoALT on the PC.
        </div>
      )}
      <AlertsRow on={alertsOn} busy={alertsBusy} onChange={onAlertsChange} />
      {snap.role === "readonly" && (
        <div className="rounded-xl border border-white/10 bg-white/5 px-4 py-2 text-xs text-zinc-300">
          This device is paired as <strong>View only</strong>. Change permissions in RoALT Settings → Remote to enable
          remote actions.
        </div>
      )}

      {snap.limited && (
        <div className="rounded-xl border border-white/10 bg-white/5 px-4 py-2 text-xs text-zinc-300">
          This device is limited to some accounts, so other accounts and controls for the whole PC are left out.
        </div>
      )}
    </>
  );
}

function AlertsRow({ on, busy, onChange }: { on: boolean; busy: boolean; onChange: (on: boolean) => void }) {
  const blocker = alertsBlockerHere();
  return (
    <div className="flex items-center justify-between gap-3 rounded-xl border border-white/10 bg-white/5 px-4 py-2 text-xs text-zinc-300">
      <span>{blocker ?? "Alerts on this device"}</span>
      {!blocker && (
        <button
          type="button"
          role="switch"
          aria-checked={on}
          aria-label="Alerts on this device"
          disabled={busy}
          onClick={() => onChange(!on)}
          className={`relative h-5 w-9 shrink-0 rounded-full transition disabled:opacity-50 ${on ? "bg-lime-400" : "bg-white/15"}`}
        >
          <span
            className={`absolute top-0.5 h-4 w-4 rounded-full bg-zinc-950 transition-all ${on ? "left-[18px]" : "left-0.5"}`}
          />
        </button>
      )}
    </div>
  );
}
