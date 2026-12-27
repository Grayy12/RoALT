import type { AccountStatus, AccountSummary, Presence } from "../../../api";
import type { Key } from "../../../i18n";

export type Filter =
  "all" | "inGame" | "online" | "offline" | Exclude<AccountStatus, "valid"> | "standing" | "fav" | "own";
export const FILTERS: { key: Filter; label: Key }[] = [
  { key: "all", label: "accounts.filter.all" },
  { key: "inGame", label: "accounts.presence.inGame" },
  { key: "online", label: "accounts.presence.online" },
  { key: "offline", label: "accounts.presence.offline" },
  { key: "invalid", label: "accounts.status.invalid" },
  { key: "challenged", label: "accounts.status.challenged" },
  { key: "unknown", label: "accounts.status.unknown" },
  { key: "standing", label: "accounts.filter.standing" },
  { key: "fav", label: "accounts.filter.fav" },
  { key: "own", label: "accounts.detail.overrides" },
];

const hasOwn = (a: AccountSummary) =>
  a.fpsCap !== null ||
  a.launchArgs !== null ||
  a.fullQuality ||
  a.discordMuted ||
  a.allowDisconnect ||
  a.rejoinSameServer ||
  a.profile?.muteOnLaunch !== undefined ||
  Object.keys(a.customFlags).length > 0;

const shownKey = (a: AccountSummary, p?: Presence): Filter | "valid" => {
  if (a.status !== "valid") return a.status;
  if (!p || p.kind === "unknown") return "valid";
  return p.kind === "studio" ? "online" : p.kind;
};
export const inFilter = (a: AccountSummary, f: Filter, p?: Presence) =>
  f === "all" ||
  (f === "fav"
    ? a.favourite
    : f === "own"
      ? hasOwn(a)
      : f === "standing"
        ? a.standing === "banned" || a.standing === "warned"
        : shownKey(a, p) === f);

export function countByFilter(matching: AccountSummary[], presence: Map<number, Presence> | undefined) {
  const out: Record<Filter, number> = {
    all: matching.length,
    inGame: 0,
    online: 0,
    offline: 0,
    invalid: 0,
    challenged: 0,
    unknown: 0,
    standing: 0,
    fav: 0,
    own: 0,
  };
  for (const a of matching) {
    if (a.favourite) out.fav++;
    if (hasOwn(a)) out.own++;
    if (a.standing === "banned" || a.standing === "warned") out.standing++;
    const k = shownKey(a, presence?.get(a.id));
    if (k !== "valid") out[k]++;
  }
  return out;
}
