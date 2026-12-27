import type { AccountSummary, GameServer, PrivateServer, PrivateServerPage, ServerOrder, ServerPage } from "../../api";
import { accounts } from "./accounts";
import { MIN } from "./clock";
import { OBBY } from "./presence";

export function fakeServers(placeId: number): GameServer[] {
  let seed = placeId % 2147483647 || 1;
  const rnd = () => (seed = (seed * 48271) % 2147483647) / 2147483647;
  const hex = (n: number) => Array.from({ length: n }, () => Math.floor(rnd() * 16).toString(16)).join("");
  return Array.from({ length: 140 }, () => ({
    id: `${hex(8)}-${hex(4)}-4${hex(3)}-a${hex(3)}-${hex(12)}`,
    playing: Math.floor(rnd() * 13),
    maxPlayers: 12,
    fps: Math.round((55 + rnd() * 5) * 10) / 10,
    ping: 30 + Math.floor(rnd() * 150),
    friendCount: null,
  }));
}
export function serverPage(
  placeId: number,
  order: ServerOrder,
  excludeFull: boolean,
  limit: number,
  cursor?: string,
): ServerPage {
  const by: Record<ServerOrder, (a: GameServer, b: GameServer) => number> = {
    occupancyDesc: (a, b) => b.playing - a.playing,
    occupancyAsc: (a, b) => a.playing - b.playing,
    recommended: (a, b) => (a.ping ?? 0) - (b.ping ?? 0) + (b.playing - a.playing) * 10,
    bestLatency: (a, b) => (a.ping ?? 0) - (b.ping ?? 0),
  };
  const list = fakeServers(placeId)
    .filter((s) => !excludeFull || s.playing < s.maxPlayers)
    .sort(by[order]);
  const from = Number(cursor) || 0;
  return {
    servers: list.slice(from, from + limit),
    nextCursor: from + limit < list.length ? String(from + limit - 3) : null,
  };
}

export const SIGNED_IN_ONLY =
  "Pick an account to sort by Recommended or Best latency: Roblox only does that for a signed-in account.";

let guest = { minute: 0, calls: 0 };
export function guestLimited() {
  const minute = Math.floor(Date.now() / MIN);
  guest = guest.minute === minute ? { minute, calls: guest.calls + 1 } : { minute, calls: 1 };
  return guest.calls > 3 ? Math.ceil(((minute + 1) * MIN - Date.now()) / 1000) : 0;
}

export function privatePage(placeId: number, a: AccountSummary): PrivateServerPage {
  const s = (
    vipServerId: number,
    name: string,
    ownerName: string | null,
    playing: number,
    maxPlayers: number,
    joinable: boolean,
  ): PrivateServer => {
    const ownerId =
      accounts.find((x) => x.username === ownerName)?.userId ?? (ownerName ? 1_000_000 + vipServerId : null);
    return {
      vipServerId,
      name,
      ownerId,
      ownerName,
      playing,
      maxPlayers,
      jobId: playing ? crypto.randomUUID() : null,
      accessCode: joinable ? crypto.randomUUID() : null,
    };
  };
  const servers =
    placeId === OBBY.placeId
      ? []
      : [
          s(70011, "Nova's VIP", "nova_builds", 3, 12, true),
          s(70012, "Trade hub", "lunatrades", 0, 12, true),
          s(70013, "Kai's friends only", "skyrunner_k", 11, 12, false),
          s(70014, "", null, 2, 8, false),
        ];
  return { servers, nextCursor: null, joinRestricted: a.username === "studio_nova" };
}
