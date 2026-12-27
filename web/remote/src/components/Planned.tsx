import { useEffect, useRef, useState } from "react";
import { accountName } from "../fleet";
import { fmtWhen } from "../format";
import { has, type PcRuntime, type RemoteManager } from "../transport";
import type { RemoteSchedule, RemoteSchedules, RemoteSnapshot } from "../types";
import { parseSchedules } from "../validate";

const REFRESH_MS = 30_000;
const MIN_SECS = 60;
const MAX_SECS = 7 * 24 * 3600;
const LATER: [string, string][] = [
  ["30", "In 30 minutes"],
  ["60", "In 1 hour"],
  ["120", "In 2 hours"],
  ["240", "In 4 hours"],
  ["480", "In 8 hours"],
  ["at", "At a time…"],
];

export type When = { choice: string; at: string };
export const NOW: When = { choice: "now", at: "" };

export function secondsUntil(when: When, now: number): number | null {
  const secs = when.choice === "at" ? Math.round((new Date(when.at).getTime() - now) / 1000) : Number(when.choice) * 60;
  return secs >= MIN_SECS && secs <= MAX_SECS ? secs : null;
}

function localInput(ms: number): string {
  const d = new Date(ms);
  return new Date(ms - d.getTimezoneOffset() * 60_000).toISOString().slice(0, 16);
}

export function usePlanned(manager: RemoteManager, rt: PcRuntime) {
  const [planned, setPlanned] = useState<RemoteSchedules | null>(null);
  const asked = useRef(0);
  const pcId = rt.pc.pcId;
  const online = rt.status === "online" && has(rt, "schedules");

  const ask = async (cmd: Record<string, unknown>) => {
    const mine = ++asked.current;
    const next = parseSchedules(await manager.rpc(pcId, cmd));
    if (mine === asked.current) setPlanned(next);
  };

  useEffect(() => {
    if (!online) return;
    const refresh = () => void ask({ op: "scheduleList" }).catch(() => {});
    refresh();
    const timer = window.setInterval(refresh, REFRESH_MS);
    return () => window.clearInterval(timer);
  }, [pcId, online]);

  return { planned, ask };
}

export function WhenPicker({ when, onChange }: { when: When; onChange: (when: When) => void }) {
  const field = "min-h-11 rounded-xl border border-white/10 bg-black/40 px-3 text-sm text-white";
  return (
    <div className="flex flex-wrap items-center gap-2">
      <select
        aria-label="When"
        value={when.choice}
        onChange={(e) =>
          onChange({ choice: e.target.value, at: e.target.value === "at" ? localInput(Date.now() + 3_600_000) : "" })
        }
        className={field}
      >
        <option value="now">Now</option>
        {LATER.map(([value, label]) => (
          <option key={value} value={value}>
            {label}
          </option>
        ))}
      </select>
      {when.choice === "at" && (
        <input
          type="datetime-local"
          aria-label="Time"
          value={when.at}
          min={localInput(Date.now() + MIN_SECS * 1000)}
          max={localInput(Date.now() + MAX_SECS * 1000)}
          onChange={(e) => onChange({ ...when, at: e.target.value })}
          className={`${field} min-w-0 [color-scheme:dark]`}
        />
      )}
    </div>
  );
}

function titleOf(p: RemoteSchedule, snap: RemoteSnapshot): string {
  const who = p.accounts.length === 1 ? accountName(snap, p.accounts[0]) : `${p.accounts.length} accounts`;
  if (p.favourite !== null) return `★ ${p.favourite || "Deleted favourite"} · ${who}`;
  return p.placeId === null ? who : `${who} · Place ${p.placeId}`;
}

const STATE: Record<RemoteSchedule["state"], string> = {
  waiting: "",
  running: " · starting now",
  done: " · started",
  missed: " · didn't start",
};

export function PlannedList({
  planned,
  snap,
  onCancel,
}: {
  planned: RemoteSchedules | null;
  snap: RemoteSnapshot;
  onCancel: (id: number | null) => void;
}) {
  const launches = planned?.launches.filter((p) => p.state !== "done") ?? [];
  const closeAt = planned?.closeAt ?? null;
  if (launches.length === 0 && closeAt === null) return null;
  const readonly = snap.role === "readonly";
  return (
    <div className="glass-card rounded-2xl p-4">
      <h2 className="mb-1 text-sm font-semibold text-white">Planned</h2>
      <ul className="divide-y divide-white/5">
        {closeAt !== null && (
          <Row
            title="Close every client"
            detail={fmtWhen(closeAt)}
            button={readonly ? null : "Cancel"}
            onPress={() => onCancel(null)}
          />
        )}
        {launches.map((p) => (
          <Row
            key={p.id}
            title={titleOf(p, snap)}
            detail={fmtWhen(p.at) + STATE[p.state]}
            note={p.note}
            button={readonly || p.state === "running" ? null : p.state === "waiting" ? "Cancel" : "Dismiss"}
            onPress={() => onCancel(p.id)}
          />
        ))}
      </ul>
    </div>
  );
}

function Row({
  title,
  detail,
  note,
  button,
  onPress,
}: {
  title: string;
  detail: string;
  note?: string | null;
  button: string | null;
  onPress: () => void;
}) {
  return (
    <li className="flex items-center justify-between gap-3 py-2.5">
      <div className="min-w-0 text-xs">
        <div className="break-words font-medium text-zinc-100">{title}</div>
        <div className="mt-0.5 tabular-nums text-zinc-400">{detail}</div>
        {note && <div className="mt-0.5 break-words text-amber-200">{note}</div>}
      </div>
      {button && (
        <button
          type="button"
          aria-label={`${button}: ${title}`}
          onClick={onPress}
          className="min-h-11 shrink-0 rounded-lg border border-white/10 px-3 text-xs text-zinc-200 hover:bg-white/10"
        >
          {button}
        </button>
      )}
    </li>
  );
}
