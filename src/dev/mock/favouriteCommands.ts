import { emit } from "@tauri-apps/api/event";
import type { Favourite } from "../../api";
import type { Args, NextHandler } from "./commandHandler";
import { favourites, setFavourites } from "./favourites";
import { setSettings, settings } from "./settings";

export async function handleFavourites(cmd: string, args: Args, next: NextHandler): Promise<unknown> {
  switch (cmd) {
    case "favourites_list":
      return structuredClone(favourites);
    case "favourite_save": {
      const { id, name, target: t, accountIds, inTray, options } = args.input;
      const old = favourites.find((x) => x.id === id);
      const f: Favourite = old
        ? Object.assign(old, { name, target: t, accountIds, inTray }, options ? { options } : {})
        : {
            id: Math.max(0, ...favourites.map((x) => x.id)) + 1,
            name,
            target: t,
            accountIds,
            inTray,
            sortOrder: favourites.length,
            options: options ?? { sameServer: null, fpsCap: null, groupIds: [], hotkey: "" },
          };
      if (!old) favourites.push(f);
      return structuredClone(f);
    }
    case "favourite_apply_profile": {
      const p = favourites.find((x) => x.id === args.id)?.options.profile;
      if (p) {
        const { previewFps: _, ...rest } = p;
        setSettings({ ...settings, ...rest });
        void emit("settings://changed", null);
      }
      return null;
    }
    case "favourite_shortcut":
      return "C:\Users\you\Desktop\Blox (RoALT).lnk";
    case "favourite_remove":
      setFavourites(favourites.filter((x) => x.id !== args.id));
      return null;
    case "favourites_reorder":
      (args.ids as number[]).forEach((id, i) => {
        const f = favourites.find((x) => x.id === id);
        if (f) f.sortOrder = i;
      });
      return null;
    default:
      return next(cmd, args);
  }
}
