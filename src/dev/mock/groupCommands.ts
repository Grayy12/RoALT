import { accounts, changed } from "./accounts";
import { fail, type Args, type NextHandler } from "./commandHandler";
import { favourites } from "./favourites";
import { groups, NO_DEFAULTS } from "./groups";

export async function handleGroups(cmd: string, args: Args, next: NextHandler): Promise<unknown> {
  switch (cmd) {
    case "groups_list":
      return structuredClone(groups);
    case "group_save": {
      const { id, name, color, defaults } = args.input;
      if (/["'&|<>^]/.test(defaults?.launchArgs ?? ""))
        return fail("invalid", "Launch arguments can't contain that character.");
      const g = id ? groups.find((x) => x.id === id) : undefined;
      if (g) Object.assign(g, { name, color: color ?? g.color, defaults: defaults ?? g.defaults });
      const out = g ?? {
        id: Math.max(0, ...groups.map((x) => x.id)) + 1,
        name,
        color: color ?? null,
        sortOrder: groups.length,
        defaults: defaults ?? NO_DEFAULTS,
      };
      if (!g) groups.push(out);
      changed();
      return structuredClone(out);
    }
    case "group_remove":
      groups.splice(
        groups.findIndex((g) => g.id === args.id),
        1,
      );
      accounts.forEach((a) => (a.groupIds = a.groupIds.filter((g) => g !== args.id)));
      favourites.forEach((f) => (f.options.groupIds = f.options.groupIds.filter((g) => g !== args.id)));
      changed();
      return null;
    case "group_clear_overrides": {
      const members = accounts.filter((a) => a.groupIds.includes(args.id));
      members.forEach((a) => {
        a.fpsCap = null;
        a.launchArgs = null;
        a.clientLimits = null;
        if (a.profile) a.profile = { ...a.profile, muteOnLaunch: undefined };
      });
      changed();
      return members.length;
    }
    default:
      return next(cmd, args);
  }
}
