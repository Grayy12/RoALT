import type { ActivityEvent, Crash, SecurityEvent } from "../../api";
import type { PlaytimeDay } from "../../bindings/PlaytimeDay";
import { DAY, MIN, now } from "./clock";

export const crashes: Crash[] = [
  {
    id: 3,
    instanceId: "seed-3",
    accountId: 1,
    kind: "crash",
    at: now - 50 * MIN,
    uptimeMs: 14_000,
    reason: null,
    placeId: 4410028153,
    hasLog: true,
    verdict: "early",
    advice: null,
  },
  {
    id: 2,
    instanceId: "seed-2",
    accountId: 2,
    kind: "hang",
    at: now - 5 * 60 * MIN,
    uptimeMs: 3 * 60 * MIN,
    reason: null,
    placeId: 7719004215,
    hasLog: true,
    verdict: "hang",
    advice: null,
  },
  {
    id: 1,
    instanceId: "seed-1",
    accountId: 1,
    kind: "disconnect",
    at: now - 26 * 60 * MIN,
    uptimeMs: 95 * MIN,
    reason: "Sending disconnect with reason: 277",
    placeId: 4410028153,
    hasLog: false,
    verdict: "disconnect",
    advice: {
      what: "connection lost",
      todo: "The connection to the server dropped. Auto-rejoin joins again. If it happens often, check your internet connection or VPN.",
      fix: null,
    },
  },
];

export const activity: ActivityEvent[] = [
  { id: 4, at: now - 20 * MIN, accountId: null, instanceId: null, kind: "batchDone", detail: "3/3, 0 failed" },
  { id: 3, at: now - 50 * MIN, accountId: 1, instanceId: "seed-3", kind: "crash", detail: null },
  { id: 2, at: now - 49 * MIN, accountId: 1, instanceId: "seed-4", kind: "restart", detail: "crash" },
  {
    id: 1,
    at: now - 26 * 60 * MIN,
    accountId: 1,
    instanceId: "seed-1",
    kind: "drop",
    detail: "Sending disconnect with reason: 277",
  },
];

export const securityEvents: SecurityEvent[] = [
  { id: 4, at: now - 10 * MIN, accountId: 2, kind: "cookieRevealed", detail: null },
  { id: 3, at: now - 3 * 60 * MIN, accountId: null, kind: "unlockedAfterFailures", detail: "2" },
  { id: 2, at: now - 3 * 60 * MIN - 1, accountId: null, kind: "unlockFailed", detail: null },
  { id: 1, at: now - 2 * 24 * 60 * MIN, accountId: null, kind: "deviceApproved", detail: "Pixel 8" },
];

export const playtimeDays = (): PlaytimeDay[] =>
  Array.from({ length: 30 }, (_, back) => {
    const d = new Date(now - back * DAY);
    const day = d.getFullYear() * 10_000 + (d.getMonth() + 1) * 100 + d.getDate();
    return back % 6 === 5
      ? []
      : [
          { accountId: 1, day, ms: (40 + ((back * 37) % 150)) * MIN },
          ...(back % 2 ? [{ accountId: 2, day, ms: (15 + ((back * 23) % 80)) * MIN }] : []),
        ];
  }).flat();
