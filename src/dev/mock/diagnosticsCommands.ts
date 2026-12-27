import { APP_VERSION } from "./appUpdate";
import { sleep } from "./clock";
import type { Args, NextHandler } from "./commandHandler";
import { fakeLog, logLine } from "./debugLog";

export async function handleDiagnostics(cmd: string, args: Args, next: NextHandler): Promise<unknown> {
  switch (cmd) {
    case "diagnostics_text":
      return "RoALT (preview) diagnostics";
    case "diagnostics_save":
      return null;
    case "self_verify":
      await sleep(args.online ? 700 : 200);
      return {
        sha256: "3f7a9c1e5b2d8f4a6c0e9b7d1f3a5c7e9b2d4f6a8c0e1b3d5f7a9c2e4b6d8f0a",
        version: APP_VERSION,
        state: args.online ? "unlisted" : null,
      };
    case "network_ledger":
      return [
        { host: "api.github.com", feature: "update", count: 2, lastAt: Date.now() - 600_000 },
        { host: "devforum.roblox.com", feature: "news", count: 1, lastAt: Date.now() - 120_000 },
        { host: "users.roblox.com", feature: "roblox", count: 14, lastAt: Date.now() - 20_000 },
        { host: "roalt.dev", feature: "extras", count: 1, lastAt: Date.now() - 300_000 },
      ];
    case "logs_open":
      return null;
    case "logs_clean":
      await sleep(400);
      return { files: 7, bytes: 183_500_800 };
    case "debug_tail":
      return fakeLog.slice(-(args as { lines: number }).lines);
    case "debug_log": {
      const { level, message } = args as { level: string; message: string };
      logLine(({ error: 5, warn: 4, info: 3 } as Record<string, number>)[level] ?? 2, "ui", message);
      return null;
    }
    default:
      return next(cmd, args);
  }
}
