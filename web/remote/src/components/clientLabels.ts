import type { RemoteInstance } from "../types";

export function fmtUptime(startedAt: number, endedAt: number | null): string {
  const ms = Math.max(0, (endedAt ?? Date.now()) - startedAt);
  const mins = Math.floor(ms / 60_000);
  if (mins < 60) return `${mins}m`;
  const h = Math.floor(mins / 60);
  return `${h}h ${mins % 60}m`;
}

const NEXT_LABEL = { antiAfk: "AFK", restart: "Restart", close: "Closes", relaunch: "Retry" } as const;

export function nextText(inst: RemoteInstance): string | null {
  const n = inst.next?.[0];
  if (!n) return null;
  const left = n.at - Date.now();
  return `${NEXT_LABEL[n.kind]} in ${left < 60_000 ? "<1m" : fmtUptime(0, left)}`;
}

export function previewText(status: number | undefined, off: boolean, big = false): string {
  if (off) return "Live previews are off for View-only devices on this PC";
  if (status === 1) return "Window minimized";
  if (status === 2) return "No game window yet";
  if (status === 4) return "This window can't be captured on the PC";
  return big ? "Waiting for the live view…" : "Waiting for frame…";
}

export function stateBadge(inst: RemoteInstance): { label: string; cls: string } {
  if (inst.relaunching) return { label: "Rejoining", cls: "bg-amber-400/15 text-amber-300 border-amber-400/30" };
  switch (inst.atHome ? "atHome" : inst.state) {
    case "inGame":
      return { label: "In game", cls: "bg-emerald-400/15 text-emerald-300 border-emerald-400/30" };
    case "atHome":
      return { label: "On the home page", cls: "bg-emerald-400/15 text-emerald-300 border-emerald-400/30" };
    case "joining":
    case "starting":
      return {
        label: inst.state === "starting" ? "Starting" : "Joining",
        cls: "bg-sky-400/15 text-sky-300 border-sky-400/30",
      };
    case "disconnected":
      return { label: "Disconnected", cls: "bg-red-500/20 text-red-300 border-red-400/30" };
    case "exited":
      return { label: "Exited", cls: "bg-zinc-700/40 text-zinc-400 border-white/10" };
  }
}
