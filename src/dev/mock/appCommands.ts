import { emit } from "@tauri-apps/api/event";
import type { MacPermissions } from "../../api";
import { LINUX_CAPS, MACOS_CAPS, WINDOWS_CAPS } from "../../app/platform";
import { find } from "./accounts";
import { batch } from "./batchProgress";
import { sleep } from "./clock";
import { fail, type Args, type NextHandler } from "./commandHandler";
import { mockLinux, mockMac, preview } from "./previewFlags";

const MOVE_BUSY = "Wait for the running launch, batch or auto-rejoin to finish, then move the data folder.";
let macPerms: MacPermissions = { screenRecording: false, accessibility: false };
const publicNetwork = preview.has("public");

export async function handleApp(cmd: string, args: Args, next: NextHandler): Promise<unknown> {
  switch (cmd) {
    case "app_activity":
      return null;
    case "splash_done":
      return null;
    case "browse_open":
      await sleep(300);
      if (!find(args.accountId)) return fail("notFound", "Not found.");
      void emit("browse://page", { accountId: args.accountId, path: args.path });
      return null;
    case "browse_bounds":
    case "browse_nav":
    case "browse_close":
      return null;
    case "browse_card":
      return null;
    case "data_dir_info":
      return { path: "C:\\Users\\you\\AppData\\Local\\RoALT", overridden: false };
    case "data_dir_open":
    case "window_to_tray":
    case "app_quit":
      return null;
    case "data_dir_move":
      await sleep(1200);
      if (batch && !batch.done) return fail("invalid", MOVE_BUSY);
      if (/bad/i.test(args.path)) return fail("invalid", "That folder already has a RoALT database. Pick another one.");
      location.reload();
      return new Promise(() => {});
    case "browser_data_reset":
      await sleep(300);
      return true;
    case "mcp_exe":
      return "C:\Users\you\AppData\Local\RoALT\RoALT.exe";
    case "network_status":
      return { public: mockMac || mockLinux ? false : publicNetwork };
    case "platform_caps":
      return mockMac
        ? { ...MACOS_CAPS }
        : mockLinux
          ? { ...LINUX_CAPS }
          : { ...WINDOWS_CAPS, cpus: preview.get("cpus")?.split(",").map(Number) ?? [] };
    case "macos_permissions":
      return mockMac ? { ...macPerms } : { screenRecording: true, accessibility: true };
    case "macos_request_permission":
      if (args.kind === "screenRecording" || args.kind === "screen") macPerms = { ...macPerms, screenRecording: true };
      if (args.kind === "accessibility") macPerms = { ...macPerms, accessibility: true };
      return { ...macPerms };
    case "plugin:dialog|save":
      return `C:\\Users\\you\\Documents\\${args.options?.defaultPath ?? "backup.roalt"}`;
    case "plugin:dialog|open":
      if (args.options?.filters?.[0]?.extensions?.includes("zip"))
        return "C:\\Users\\you\\Downloads\\Purple Cursor.zip";
      return args.options?.directory ? "D:\\RoALT data" : "C:\\Users\\you\\Documents\\RoALT-backup-2026-10-01.roalt";
    case "plugin:window|is_maximized":
      return false;
    default:
      return next(cmd, args);
  }
}
