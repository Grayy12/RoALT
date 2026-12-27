import { emit } from "@tauri-apps/api/event";
import { fail, type Args, type NextHandler } from "./commandHandler";
import { endInstance, instances } from "./instances";

let shutdownAt: number | null = null;
let closeAt: number | null = null;
let closeAtTimer: ReturnType<typeof setTimeout> | undefined;

export async function handleSchedules(cmd: string, args: Args, next: NextHandler): Promise<unknown> {
  switch (cmd) {
    case "shutdown_schedule": {
      const secs = args.inSecs ?? Math.ceil((args.atMs - Date.now()) / 1000);
      if (!(secs >= 60 && secs <= 7 * 24 * 3600))
        return fail("invalid", "The shutdown must be 1 minute to 7 days from now.");
      shutdownAt = Date.now() + secs * 1000;
      return shutdownAt;
    }
    case "shutdown_cancel":
      shutdownAt = null;
      return null;
    case "shutdown_status":
      return shutdownAt;
    case "close_at_schedule": {
      const secs = args.inSecs ?? Math.ceil((args.atMs - Date.now()) / 1000);
      if (!(secs >= 60 && secs <= 7 * 24 * 3600)) return fail("invalid", "Pick a time 1 minute to 7 days from now.");
      clearTimeout(closeAtTimer);
      const at = Date.now() + secs * 1000;
      closeAt = at;
      closeAtTimer = setTimeout(() => {
        closeAt = null;
        instances.forEach((i) => endInstance(i.id, "Closed"));
        void emit("app://notice", { error: false, message: "Every client was closed at the time you set." });
        void emit("app://close-at", null);
      }, secs * 1000);
      return at;
    }
    case "close_at_cancel":
      clearTimeout(closeAtTimer);
      closeAt = null;
      return null;
    case "close_at_status":
      return closeAt;
    default:
      return next(cmd, args);
  }
}
