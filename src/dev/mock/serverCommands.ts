import { accounts, EXPIRED, find } from "./accounts";
import { MIN, sleep } from "./clock";
import { fail, type Args, type NextHandler } from "./commandHandler";
import { instances } from "./instances";
import { guestLimited, privatePage, serverPage, SIGNED_IN_ONLY } from "./servers";

export async function handleServers(cmd: string, args: Args, next: NextHandler): Promise<unknown> {
  switch (cmd) {
    case "servers_list": {
      await sleep(500);
      if (![10, 25, 50, 100].includes(args.limit))
        return fail("invalid", "A server page holds 10, 25, 50 or 100 servers.");
      if (args.accountId == null) {
        const wait = guestLimited();
        if (wait) return fail("rateLimited", `Roblox is limiting requests. Try again in ${wait} s.`);
        if (args.order === "recommended" || args.order === "bestLatency") return fail("invalid", SIGNED_IN_ONLY);
      }
      if (args.placeId === 1) return fail("notFound", "Not found.");
      return serverPage(args.placeId, args.order, args.excludeFull, args.limit, args.cursor);
    }
    case "servers_emptiest": {
      await sleep(900);
      if (args.placeId === 1) return fail("notFound", "Not found.");
      const joined = instances
        .filter((i) => i.state !== "exited" && args.accountIds.includes(i.accountId))
        .map((i) => i.jobId);
      return (
        serverPage(args.placeId, "occupancyAsc", true, 100).servers.find(
          (s) => s.maxPlayers - s.playing >= args.accountIds.length && !joined.includes(s.id),
        ) ?? fail("invalid", "No public server has room for all the chosen accounts right now.")
      );
    }
    case "private_servers_list": {
      await sleep(500);
      const a = find(args.accountId);
      if (!a) return fail("notFound", "Not found.");
      if (a.status !== "valid") return fail("cookieInvalid", EXPIRED);
      if (args.placeId === 1) return fail("notFound", "Not found.");
      return privatePage(args.placeId, a);
    }
    case "server_history":
      return args.accountId === 2
        ? [
            {
              placeId: 1818,
              jobId: "0d6c3f4e-5b2a-4c1d-9e8f-7a6b5c4d3e2f",
              private: false,
              joinedAt: Date.now() - 20 * MIN,
            },
            {
              placeId: 1818,
              jobId: "1e7d4f5a-6c3b-4d2e-8f90-8b7c6d5e4f30",
              private: true,
              joinedAt: Date.now() - 180 * MIN,
            },
          ]
        : [];
    case "server_history_recent":
      await sleep(300);
      return [
        {
          placeId: 4410028153,
          jobId: "2f8e5a6b-7d4c-4e3f-9a01-9c8d7e6f5a41",
          private: false,
          joinedAt: Date.now() - 6 * MIN,
          accountIds: accounts.slice(0, 2).map((a) => a.id),
        },
        {
          placeId: 1818,
          jobId: "0d6c3f4e-5b2a-4c1d-9e8f-7a6b5c4d3e2f",
          private: false,
          joinedAt: Date.now() - 20 * MIN,
          accountIds: [2],
        },
        {
          placeId: 1818,
          jobId: "1e7d4f5a-6c3b-4d2e-8f90-8b7c6d5e4f30",
          private: true,
          joinedAt: Date.now() - 180 * MIN,
          accountIds: [2],
        },
      ];
    default:
      return next(cmd, args);
  }
}
