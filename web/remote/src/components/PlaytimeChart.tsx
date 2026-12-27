import { useState } from "react";
import { fmtDuration, fmtPcDay } from "../format";
import type { RemotePlayDay } from "../types";

export function PlaytimeChart({ days }: { days: RemotePlayDay[] }) {
  const [picked, setPicked] = useState<number | null>(null);
  const most = Math.max(...days.map((d) => d.ms), 0);
  const total = days.reduce((sum, d) => sum + d.ms, 0);
  const shown = days.find((d) => d.day === picked);
  const labelled = new Set([0, Math.floor((days.length - 1) / 2), days.length - 1]);

  return (
    <figure className="glass-card rounded-2xl p-4">
      <figcaption className="flex flex-wrap items-baseline justify-between gap-x-3">
        <span className="text-sm font-semibold text-white">Playtime per day</span>
        <span className="text-xs tabular-nums text-zinc-300">
          {shown ? `${fmtPcDay(shown.day)}: ${fmtDuration(shown.ms)}` : `${fmtDuration(total)} in ${days.length} days`}
        </span>
      </figcaption>
      {most > 0 && (
        <>
          <div className="mt-3 border-t border-white/10 pt-1 text-[11px] tabular-nums text-zinc-400">
            {fmtDuration(most)}
          </div>
          <div
            className="flex h-28 items-stretch gap-0.5 border-b border-white/20"
            onPointerLeave={() => setPicked(null)}
          >
            {days.map((d) => (
              <button
                key={d.day}
                type="button"
                aria-label={`${fmtPcDay(d.day)}: ${fmtDuration(d.ms)}`}
                onPointerEnter={() => setPicked(d.day)}
                onFocus={() => setPicked(d.day)}
                onBlur={() => setPicked(null)}
                className="group flex min-w-0 flex-1 items-end justify-center rounded-t focus-visible:outline-2 focus-visible:outline-lime-300"
              >
                <span
                  className="w-full max-w-6 rounded-t bg-lime-500 group-hover:bg-lime-300 group-focus-visible:bg-lime-300"
                  style={{ height: d.ms > 0 ? `max(2px, ${(d.ms / most) * 100}%)` : 0 }}
                />
              </button>
            ))}
          </div>
          <div className="mt-1 flex justify-between text-[11px] text-zinc-400" aria-hidden="true">
            {days
              .filter((_, i) => labelled.has(i))
              .map((d) => (
                <span key={d.day}>{fmtPcDay(d.day, { day: "numeric", month: "short" })}</span>
              ))}
          </div>
          <details className="mt-2 text-xs text-zinc-300">
            <summary className="flex min-h-11 cursor-pointer items-center">Show as a table</summary>
            <table className="w-full text-left tabular-nums">
              <thead className="text-zinc-400">
                <tr>
                  <th className="py-1 font-medium">Day</th>
                  <th className="py-1 text-right font-medium">Playtime</th>
                </tr>
              </thead>
              <tbody>
                {[...days].reverse().map((d) => (
                  <tr key={d.day} className="border-t border-white/5">
                    <td className="py-1">{fmtPcDay(d.day)}</td>
                    <td className="py-1 text-right">{fmtDuration(d.ms)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </details>
          <p className="text-[11px] text-zinc-400">Days follow the PC's clock, not this device's.</p>
        </>
      )}
    </figure>
  );
}
