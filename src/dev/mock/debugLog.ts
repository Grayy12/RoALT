import { emit } from "@tauri-apps/api/event";

const LEVEL_NAMES = ["", "TRACE", "DEBUG", "INFO", "WARN", "ERROR"];
export const fakeLog: string[] = [];
export function logLine(level: number, target: string, message: string, live = true) {
  const d = new Date();
  const line = `[${d.toISOString().slice(0, 10)}][${d.toTimeString().slice(0, 8)}][${target}][${LEVEL_NAMES[level]}] ${message}`;
  fakeLog.push(line);
  if (live) emit("log://log", { level, message: line });
}
[
  [3, "roalt", "multi-instance not active at start: another client holds the singleton"],
  [
    4,
    "roalt::roblox_api",
    "users.roblox.com/v1/users/authenticated: HTTP 401, code Some((0, 0)): This cookie is not valid or has expired. Sign in again.",
  ],
  [3, "roalt::commands", "account 3 marked Invalid: This cookie is not valid or has expired. Sign in again."],
  [2, "roalt::instances::tracker", "instance 7f3a: client log not readable: The process cannot access the file"],
  [5, "roalt", "panic in thread tokio-runtime-worker at src/instances/tracker.rs:612:9: index out of bounds"],
  [4, "roblox", "account 2 instance 7f3a: [FLog::Error] Texture failed to load (x3)"],
].forEach(([l, t, m]) => logLine(l as number, t as string, m as string, false));
setInterval(() => logLine(1 + Math.ceil(Math.random() * 4), "roalt::mock", "periodic mock line"), 4000);
