import type { AutoBackupLast } from "../../bindings/AutoBackupLast";
import { accounts } from "./accounts";
import { sleep } from "./clock";
import { fail, type Args, type NextHandler } from "./commandHandler";
import { favourites } from "./favourites";
import { groups } from "./groups";
import { preview } from "./previewFlags";
import { setSettings, settings } from "./settings";

let autoBackupLast: AutoBackupLast | null = null;
const autoBackupStatus = () => ({
  last: autoBackupLast,
  kept: autoBackupLast ? Math.min(3, settings.autoBackup.keep) : 0,
});

export async function handleBackups(cmd: string, args: Args, next: NextHandler): Promise<unknown> {
  switch (cmd) {
    case "backup_export":
      await sleep(600);
      return accounts.length;
    case "config_export":
      await sleep(400);
      return { groups: groups.length, favourites: favourites.length - 1, leftOut: 1 };
    case "config_preview":
      await sleep(300);
      return {
        newGroups: ["Traders"],
        newFavourites: ["Pet Simulator 99"],
        skippedFavourites: favourites.slice(0, 1).map((f) => f.name),
        settingsChanged: ["fpsCap", "antiAfk", "language", "somethingNew"],
      };
    case "config_import":
      await sleep(600);
      return { added: 1, updated: 0, skipped: 1, failed: 0, settings: args.settings ? true : null, failures: [] };
    case "auto_backup_status":
      return autoBackupStatus();
    case "auto_backup_set":
      if (args.everyDays === 0) {
        setSettings({ ...settings, autoBackup: { everyDays: 0, keep: 5, folder: "" } });
        autoBackupLast = null;
        return autoBackupStatus();
      }
      await sleep(900);
      setSettings({ ...settings, autoBackup: { everyDays: args.everyDays, keep: args.keep, folder: args.folder } });
      autoBackupLast = { at: Date.now(), bytes: 1_240_000, error: null };
      return autoBackupStatus();
    case "auto_backup_run":
      await sleep(900);
      autoBackupLast =
        preview.get("autobackup") === "fail"
          ? { at: Date.now(), bytes: 0, error: "RoALT can't write to that folder. Pick another one." }
          : { at: Date.now(), bytes: 1_240_000, error: null };
      return autoBackupStatus();
    case "auto_backup_test":
      await sleep(700);
      return { accounts: accounts.length, groups: groups.length, favourites: favourites.length };
    case "backup_import":
      await sleep(800);
      if (args.password !== "password") return fail("wrongPassword", "Wrong password.");
      return {
        added: 2,
        updated: args.onConflict === "replace" ? 7 : 0,
        skipped: args.onConflict === "skip" ? 7 : 0,
        failed: 0,
        settings: args.settings ? true : null,
        failures: [],
      };
    default:
      return next(cmd, args);
  }
}
