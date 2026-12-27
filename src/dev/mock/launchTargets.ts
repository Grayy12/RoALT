import type { LaunchTarget, ParsedInput } from "../../api";
import { SKY } from "./presence";

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
const SHARE_TYPES = [
  "Server",
  "ExperienceInvite",
  "ExperienceDetails",
  "ExperienceAffiliate",
  "ExperienceEvent",
  "Profile",
];
const idOf = (v?: string) => (v && /^\d{1,15}$/.test(v) && Number(v) > 0 ? Number(v) : null);
const target = (t: LaunchTarget): ParsedInput => ({ kind: "target", target: t });
const bad = (reason: string): ParsedInput => ({ kind: "invalid", reason });
const follow = (v?: string) =>
  idOf(v) ? target({ kind: "followUser", userId: Number(v) }) : bad("That user ID isn't valid.");

export function parseTarget(raw: string): ParsedInput {
  const s = raw.trim().replace(/^<|>$/g, "");
  if (!s) return bad("Paste a game link, an ID or @username.");
  if (idOf(s)) return target({ kind: "place", placeId: Number(s), launchData: null });
  if (UUID.test(s)) return { kind: "jobIdOnly", jobId: s.toLowerCase() };
  if (/^@[A-Za-z0-9_]{3,20}$/.test(s)) return { kind: "username", name: s.slice(1) };
  if (!s.includes(".") && !s.includes("/") && !s.includes(":"))
    return bad("To search for a game by name, use Browse games. To join a player, put @ before their username.");
  if (/^roblox-(player|studio)/i.test(s))
    return bad("That launch link carries a sign-in ticket. Paste the game link instead.");
  let u: URL;
  try {
    u = new URL(/^[a-z][a-z0-9+.-]*:/i.test(s) ? s : `https://${s}`);
  } catch {
    return bad("That doesn't look like a link.");
  }
  const q = new Map([...u.searchParams].reverse().map(([k, v]) => [k.toLowerCase(), v]));
  if (u.protocol === "roalt:" || /^(www\.)?roalt\.dev$/i.test(u.hostname)) {
    const route = (u.protocol === "roalt:" ? `${u.host}${u.pathname}` : u.pathname)
      .replace(/^\/+|\/+$/g, "")
      .toLowerCase();
    if (route !== "play") return { kind: "unsupported", reason: "That link doesn't point to a game." };
    const placeId = idOf(q.get("place"));
    if (!placeId) return bad("That place ID isn't valid.");
    const job = q.get("job");
    if (job === undefined) return target({ kind: "place", placeId, launchData: null });
    return UUID.test(job)
      ? target({ kind: "server", placeId, jobId: job.toLowerCase() })
      : bad("That server ID isn't valid.");
  }
  if (u.protocol === "roblox:") {
    const route = `${u.host}${u.pathname}`.replace(/^\/+|\/+$/g, "").toLowerCase();
    if (route === "" || route === "experiences/start") return fromQuery(q);
    if (route === "navigation/home") return target({ kind: "home" });
    if (route === "navigation/share_links") return share(q);
    if (route === "navigation/profile") return follow(q.get("userid"));
    if (route === "navigation/game_details") {
      const universeId = idOf(q.get("gameid"));
      return universeId ? target({ kind: "universe", universeId }) : bad("That game ID isn't valid.");
    }
    return { kind: "unsupported", reason: "That Roblox app link doesn't open a game." };
  }
  if (!/^(www\.|web\.|m\.)?roblox\.com$/i.test(u.hostname)) return bad("Only roblox.com links work here.");
  const seg = u.pathname.split("/").filter(Boolean);
  if (seg.length > 1 && /^[a-z]{2}(-[a-z0-9]{2,4})?$/i.test(seg[0])) seg.shift();
  const [a = "", b] = seg.map((x) => x.toLowerCase());
  if (a === "games" && b === "start") return fromQuery(q);
  if (a === "games") return idOf(b) ? fromQuery(new Map([...q, ["placeid", b]])) : bad("That place ID isn't valid.");
  if (a === "share" || a === "share-links") return share(q);
  if (a === "users") return follow(b);
  return { kind: "unsupported", reason: "That roblox.com page isn't a game." };
}

function fromQuery(q: Map<string, string>): ParsedInput {
  const placeId = idOf(q.get("placeid") ?? q.get("id"));
  if (!placeId) return q.has("userid") ? follow(q.get("userid")) : bad("That place ID isn't valid.");
  const link = q.get("linkcode") ?? q.get("privateserverlinkcode");
  if (link !== undefined)
    return /^\d{1,64}$/.test(link)
      ? target({ kind: "privateLink", placeId, linkCode: link })
      : bad("That private server link code isn't valid.");
  const access = q.get("accesscode");
  if (access !== undefined)
    return UUID.test(access)
      ? target({ kind: "privateAccess", placeId, accessCode: access.toLowerCase() })
      : bad("That access code isn't valid.");
  const job = q.get("gameinstanceid");
  if (job !== undefined)
    return UUID.test(job)
      ? target({ kind: "server", placeId, jobId: job.toLowerCase() })
      : bad("That job ID isn't valid.");
  return target({ kind: "place", placeId, launchData: q.get("launchdata") || null });
}

function share(q: Map<string, string>): ParsedInput {
  const code = q.get("code") ?? "";
  if (!/^[A-Za-z0-9_-]{1,128}$/.test(code)) return bad("That share link's code isn't valid.");
  if (q.get("v")?.toLowerCase() === "v2") return target({ kind: "shareLinkV2", code });
  if (!q.has("type")) return bad("That share link is missing its type.");
  const type = SHARE_TYPES.find((t) => t.toLowerCase() === q.get("type")?.toLowerCase());
  return type
    ? target({ kind: "shareLink", code, linkType: type })
    : { kind: "unsupported", reason: "That share link isn't for a game." };
}

export const placeOfTarget = (t: LaunchTarget) =>
  "placeId" in t ? t.placeId : t.kind === "shareLink" ? SKY.placeId : null;
