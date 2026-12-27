import type { ActivityKind, CrashKind } from "./types";

export function fmtDuration(ms: number): string {
  const mins = Math.floor(Math.max(0, ms) / 60_000);
  if (mins < 1) return ms > 0 ? "under 1 min" : "none";
  if (mins < 60) return `${mins} min`;
  return mins % 60 ? `${Math.floor(mins / 60)} h ${mins % 60} min` : `${mins / 60} h`;
}

export function fmtPcDay(
  day: number,
  options: Intl.DateTimeFormatOptions = { weekday: "short", day: "numeric", month: "short" },
): string {
  return new Date(Math.floor(day / 10_000), (Math.floor(day / 100) % 100) - 1, day % 100).toLocaleDateString(
    undefined,
    options,
  );
}

export function fmtWhen(at: number): string {
  return new Date(at).toLocaleString(undefined, { day: "numeric", month: "short", hour: "numeric", minute: "2-digit" });
}

export const CRASH_KIND: Record<CrashKind, string> = {
  crash: "Crashed",
  disconnect: "Disconnected",
  hang: "Froze",
  mem: "Restarted: too much memory",
  timed: "Restarted on its timer",
};

export const ACTIVITY_KIND: Record<ActivityKind, string> = {
  launch: "Joined a game",
  drop: "Disconnected",
  crash: "Crashed",
  hang: "Froze",
  signIn: "Sign-in trouble",
  restart: "Relaunched",
  gaveUp: "Stopped relaunching",
  breaker: "Gave up after too many restarts",
  throttled: "Slowed down to save memory",
  refused: "Roblox refused the launch",
  batchDone: "Batch finished",
  afkBlocked: "Anti-AFK paused: Windows locked",
  afkMissed: "Anti-AFK couldn't press a key",
  held: "Take control",
  closed: "Closed by RoALT",
  outage: "Roblox or the connection went down",
  recovered: "Back after the outage",
  woke: "PC woke from sleep",
  fleetUpdated: "Clients restarted for a Roblox update",
  tuned: "Tuner",
  agent: "AI agent",
  unlocked: "Unlocked",
};

const CLOSED_BY: Record<string, string> = {
  timer: "Its run reached the time limit",
  memory: "The PC's memory stayed too full",
  tuner: "It took this PC over its limit",
};

export function activityDetail(kind: ActivityKind, detail: string | null): string | null {
  if (!detail || kind === "tuned") return null;
  if (kind === "restart" && Object.hasOwn(CRASH_KIND, detail)) return CRASH_KIND[detail as CrashKind];
  if (kind === "held") return detail === "on" ? "On" : "Off";
  if (kind === "closed" && Object.hasOwn(CLOSED_BY, detail)) return CLOSED_BY[detail];
  return detail;
}

export const VERDICT: Record<string, string> = {
  crashed: "The client itself crashed: Roblox or Windows recorded the fault.",
  noLog: "It ended before writing a log. Look at your antivirus, the Roblox install or the client's version.",
  early: "It closed within 30 seconds with no crash recorded: something closed it, or it closed itself.",
  unknown: "No crash was recorded: it was closed by hand, by another program or by itself.",
};
