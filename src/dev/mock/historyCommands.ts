import type { NightReport } from "../../api";
import { accounts } from "./accounts";
import { MIN, now, sleep } from "./clock";
import { fail, type Args, type NextHandler } from "./commandHandler";
import { activity, crashes, playtimeDays, securityEvents } from "./history";
import { DEMO, preview } from "./previewFlags";

let away: NightReport | null = {
  from: now - 9 * 60 * MIN,
  to: now - 5 * MIN,
  rows: [
    { accountId: 2, drops: 1, rejoined: 0, restarts: 0, gaveUp: 1, signIn: true, lastReason: null, needsYou: true },
    {
      accountId: 1,
      drops: 3,
      rejoined: 2,
      restarts: 1,
      gaveUp: 0,
      signIn: false,
      lastReason: "Sending disconnect with reason: 277",
      needsYou: false,
    },
  ],
};

export async function handleHistory(cmd: string, args: Args, next: NextHandler): Promise<unknown> {
  switch (cmd) {
    case "away_report":
      return preview.has("away") ? away : null;
    case "away_dismiss":
      away = null;
      return null;
    case "crashes_list":
      return structuredClone(crashes);
    case "crash_open_log":
      return crashes.some((c) => c.id === args.id && c.hasLog) ? null : fail("notFound", "Not found.");
    case "activity_list":
      return structuredClone(activity);
    case "security_events":
      return DEMO ? [] : structuredClone(securityEvents);
    case "crashes_export":
    case "activity_export":
    case "playtime_export":
      await sleep(300);
      return null;
    case "playtime_days":
      return DEMO ? [] : playtimeDays();
    case "playtime_list":
      await sleep(300);
      return [
        {
          accountId: accounts[0].id,
          placeId: 4410028153,
          ms: 3 * 3_600_000 + 12 * 60_000,
          lastPlayed: Date.now() - 20 * 60_000,
        },
        { accountId: accounts[1].id, placeId: 4410028153, ms: 95 * 60_000, lastPlayed: Date.now() - 3 * 3_600_000 },
        { accountId: accounts[2].id, placeId: 7719004215, ms: 42 * 60_000, lastPlayed: Date.now() - 26 * 3_600_000 },
      ];
    default:
      return next(cmd, args);
  }
}
