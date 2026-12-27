import type { TimetableInput, TimetableRule } from "../../api";
import { DAY, now } from "./clock";
import { fail, type Args, type NextHandler } from "./commandHandler";
import { favourites } from "./favourites";

const rule = (id: number, accountIds: number[], favouriteIds: number[], hour: number, everyDays: number) => ({
  id,
  accountIds,
  favouriteIds,
  minuteOfDay: hour * 60,
  everyDays,
  startClosed: true,
  enabled: true,
});

let rules: Omit<TimetableRule, "next">[] = [
  { ...rule(1, [1], [1, 2], 10, 1), lastRun: null },
  {
    ...rule(2, [2, 3], [1, 2, 3], 18, 2),
    lastRun: { at: now - DAY, favourite: "Sky Islands", moved: 1, skipped: [3] },
  },
];

function nextOf(r: Omit<TimetableRule, "next">): TimetableRule["next"] {
  const favouriteId = r.favouriteIds[r.lastRun ? 1 % r.favouriteIds.length : 0];
  if (!r.enabled || favouriteId === undefined) return null;
  const at = new Date(r.lastRun?.at ?? now);
  const passed = at.getHours() * 60 + at.getMinutes() >= r.minuteOfDay;
  if (r.lastRun) at.setDate(at.getDate() + r.everyDays);
  else if (passed) at.setDate(at.getDate() + 1);
  const pad = (n: number) => String(n).padStart(2, "0");
  return { date: `${at.getFullYear()}-${pad(at.getMonth() + 1)}-${pad(at.getDate())}`, favouriteId };
}

function shown(r: Omit<TimetableRule, "next">): TimetableRule {
  const favouriteIds = r.favouriteIds.filter((id) => favourites.some((f) => f.id === id));
  const kept = { ...r, favouriteIds, enabled: r.enabled && favouriteIds.length > 0 };
  return { ...kept, next: nextOf(kept) };
}

export async function handleTimetable(cmd: string, args: Args, next: NextHandler): Promise<unknown> {
  switch (cmd) {
    case "timetable_list":
      return rules.map(shown);
    case "timetable_save": {
      const { id, ...input } = args.input as TimetableInput;
      if (!input.accountIds.length) return fail("invalid", "Pick at least one account.");
      if (!input.favouriteIds.length) return fail("invalid", "Pick at least one favourite.");
      if (input.minuteOfDay < 0) return fail("invalid", "Pick a time.");
      if (id) rules = rules.map((r) => (r.id === id ? { ...r, ...input } : r));
      else rules = [...rules, { ...input, id: Math.max(0, ...rules.map((r) => r.id)) + 1, lastRun: null }];
      return null;
    }
    case "timetable_remove":
      rules = rules.filter((r) => r.id !== args.id);
      return null;
    default:
      return next(cmd, args);
  }
}
