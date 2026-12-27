import type { AccountInfo, AccountSummary } from "../../api";
import { DAY, now } from "./clock";
import { presenceOf } from "./presence";

export function headshot(seed: number) {
  const skin = ["#F5CD9B", "#E0A878", "#C68642", "#8D5524", "#FFDBAC"][seed % 5];
  const shirt = ["#2B2F36", "#3A6EA5", "#7A3E9D", "#2E7D5B", "#B23A48"][(seed % 7) % 5];
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 48 48"><rect x="8" y="36" width="32" height="12" fill="${shirt}"/><rect x="13" y="9" width="22" height="24" fill="${skin}"/><rect x="18" y="18" width="3" height="4" fill="#111"/><rect x="27" y="18" width="3" height="4" fill="#111"/><rect x="20" y="27" width="8" height="2" fill="#111"/></svg>`;
  return `data:image/svg+xml,${encodeURIComponent(svg)}`;
}
export const NO_HEADSHOT = 8;

const ABOUT: Record<number, string> = {
  1: [
    "Builder and scripter. Sky Islands team since 2019.",
    "Commissions open for maps, UI and small systems; message me first.",
    "No trades, no group invites, please. Alts: nova_alt01, nova_alt02, nova_event.",
    "If you find a bug in one of my games, the group wall is the fastest way to reach me.",
  ].join("\n"),
  4: "Fair trades only. Check my rap before asking.",
  7: "Studio account for testing places.",
};

export const infos = new Map<number, AccountInfo>();

export function makeInfo(a: AccountSummary): AccountInfo {
  const i = a.id;
  const r = (n: number) => ((a.userId % 9973) * (i + 3)) % n;
  const missing = a.status === "invalid" ? ["robux", "presence", "email", "2-step", "pin", "phone"] : [];
  if (i === NO_HEADSHOT) missing.push("avatar");
  const has = (part: string) => !missing.includes(part);
  return {
    accountId: i,
    userId: a.userId,
    username: a.username,
    displayName: a.displayName,
    description: ABOUT[i] ?? "",
    created: new Date(now - (420 + r(2400)) * DAY).toISOString(),
    isBanned: i === 9,
    verifiedBadge: i === 1,
    headshotUrl: has("avatar") ? headshot(a.userId) : null,
    robux: has("robux") ? (i === 1 ? 1_284_500 : r(15000)) : null,
    subscription: i === 1 ? "plus" : i === 4 ? "premium" : "none",
    friends: r(200),
    followers: r(1500),
    following: r(90),
    emailVerified: has("email") ? i % 3 !== 2 : null,
    twoStepMethods: has("2-step") ? (i % 4 === 3 ? [] : ["Authenticator", "Email"].slice(0, 1 + (i % 2))) : null,
    pinEnabled: has("pin") ? i % 2 === 1 : null,
    phoneVerified: has("phone") ? i % 3 === 0 : null,
    ageChecked: null,
    presence: has("presence") ? presenceOf(a) : null,
    fetchedAt: Date.now(),
    unavailable: missing,
  };
}
