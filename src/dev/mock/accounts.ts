import { emit } from "@tauri-apps/api/event";
import type { AccountStatus, AccountSummary } from "../../api";
import { DAY, MIN, now } from "./clock";

const seed: [string, string, string, number, AccountStatus, number[], boolean][] = [
  ["Main", "Nova", "nova_builds", 2840197733, "valid", [1], true],
  ["Alt 01", "Nova Alt", "nova_alt01", 4519920471, "valid", [2], false],
  ["Alt 02", "Nova Alt", "nova_alt02", 4519987310, "valid", [2], false],
  ["Trader", "Quiet Market", "quietmarket", 1977304452, "challenged", [4], true],
  ["AFK 1", "unit one", "afk_unit_1", 5102947781, "valid", [3], false],
  ["AFK 2", "unit two", "afk_unit_2", 5102951106, "invalid", [3], false],
  ["Builder", "Nova Studio", "studio_nova", 3308812290, "valid", [5], false],
  ["", "test acc", "nova_test_acc", 5560021849, "valid", [5], false],
  ["Event", "Nova Events", "nova_event", 4870033617, "unknown", [], false],
];

export let accounts: AccountSummary[] = seed.map(
  ([alias, displayName, username, userId, status, groupIds, favourite], i) => ({
    id: i + 1,
    userId,
    username,
    displayName,
    alias,
    notes: i === 0 ? "Main account. Don't trade from here." : "",
    favourite,
    sortOrder: i,
    groupIds,
    status,
    statusCheckedAt: status === "unknown" ? null : now - (i + 2) * MIN,
    createdAt: now - (40 - i * 3) * DAY,
    allowDisconnect: false,
    rejoinSameServer: i === 2,
    launchArgs: null,
    discordMuted: false,
    fpsCap: i === 1 ? 15 : null,
    fullQuality: false,
    main: i === 0,
    customFlags: {},
    clientLimits:
      i === 2 ? { limits: { cpuCap: 25, eco: true, trimEveryMin: 15, affinity: null }, antiAfk: false } : null,
    profile: null,
    refreshedAt: i === 0 ? now - 2 * DAY : null,
    standing: i === 7 ? "banned" : i === 6 ? "warned" : status === "unknown" ? "unknown" : "good",
    standingUntil: i === 7 ? now + 3 * DAY : null,
  }),
);

export const setAccounts = (next: AccountSummary[]) => {
  accounts = next;
};

export const EXPIRED = "This cookie is not valid or has expired. Sign in again.";

export const changed = () => void emit("accounts://changed");
export const find = (id: number) => accounts.find((a) => a.id === id);

export function addFake(username: string): AccountSummary {
  const id = Math.max(0, ...accounts.map((a) => a.id)) + 1;
  const a: AccountSummary = {
    id,
    userId: 6000000000 + id,
    username,
    displayName: username.replace(/_/g, " "),
    alias: "",
    notes: "",
    favourite: false,
    sortOrder: accounts.length,
    groupIds: [],
    status: "valid",
    statusCheckedAt: Date.now(),
    createdAt: Date.now(),
    allowDisconnect: false,
    rejoinSameServer: false,
    launchArgs: null,
    discordMuted: false,
    fpsCap: null,
    fullQuality: false,
    main: false,
    customFlags: {},
    clientLimits: null,
    profile: null,
    refreshedAt: null,
    standing: "good",
    standingUntil: null,
  };
  accounts.push(a);
  changed();
  return a;
}
