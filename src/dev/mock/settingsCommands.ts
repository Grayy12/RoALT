import { emit } from "@tauri-apps/api/event";
import { APP_VERSION, setAppUpdate } from "./appUpdate";
import { fail, type Args, type NextHandler } from "./commandHandler";
import { setSettings, settings } from "./settings";

export async function handleSettings(cmd: string, args: Args, next: NextHandler): Promise<unknown> {
  switch (cmd) {
    case "settings_get":
      return { ...settings };
    case "settings_set":
      if (/["'&|<>^]/.test(args.patch.launchArgs ?? ""))
        return fail("invalid", "Launch arguments can't contain that character.");
      if (args.patch.memRestartMb && args.patch.memRestartMb < 512)
        return fail("invalid", "The memory limit must be 0 (off) or 512 to 65 536 MB.");
      if (args.patch.fpsCap && args.patch.fpsCap < 5)
        return fail("invalid", "The FPS cap must be 0 (off) or 5 to 360.");

      if (args.patch.antiAfk && (args.patch.antiAfk.intervalMin < 1 || args.patch.antiAfk.intervalMin > 19))
        return fail("invalid", "Anti-AFK must press a key every 1 to 19 minutes.");
      if (
        args.patch.discord &&
        args.patch.discord.statusEveryMin !== 0 &&
        (args.patch.discord.statusEveryMin < 5 || args.patch.discord.statusEveryMin > 1440)
      )
        return fail("invalid", "The status summary must be off (0) or every 5 minutes to 24 hours.");
      if (
        args.patch.discord &&
        args.patch.discord.reportAt !== "" &&
        !/^([01]\d|2[0-3]):[0-5]\d$/.test(args.patch.discord.reportAt)
      )
        return fail("invalid", "The night report must be off or at a time like 07:00.");
      if (args.patch.panicHotkey && !/^((ctrl|shift|alt|super)\+)*[^+]+$/i.test(args.patch.panicHotkey))
        return fail("invalid", `"${args.patch.panicHotkey}" isn't a key combination, like Ctrl+Shift+F12.`);
      if (args.patch.selfUpdate === false && settings.selfUpdate) {
        setAppUpdate(null);
        void emit("app://update", { current: APP_VERSION, available: null });
      }
      setSettings({ ...settings, ...args.patch });
      return { ...settings };
    default:
      return next(cmd, args);
  }
}
