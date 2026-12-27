import type { LaunchTarget } from "../../api";
import { sleep } from "./clock";
import { fail, type Args, type NextHandler } from "./commandHandler";
import { art, CATALOG, fakeGame, fakePlayer, fakeStats } from "./games";

export async function handleGames(cmd: string, args: Args, next: NextHandler): Promise<unknown> {
  switch (cmd) {
    case "game_info":
      await sleep(400);
      return args.placeId === 1 ? fail("notFound", "Not found.") : fakeGame(args.placeId);
    case "game_stats":
      await sleep(700);
      return fakeStats(args.universeId);
    case "player_stats":
      await sleep(600);
      return args.userId === 1 ? fail("notFound", "Not found.") : fakePlayer(args.userId);
    case "games_popular": {
      await sleep(500);
      const games = (names: string[], seed: number) =>
        names.map((name, i) => ({
          universeId: seed + i,
          rootPlaceId: 4410028153 + seed + i,
          name,
          playing: 120_000 - i * 9_000 - seed,
          upVotes: 9_000 - i * 400,
          downVotes: 600 + i * 90,
          iconUrl: art(name),
        }));
      return [
        {
          id: "top-trending",
          name: "Top Trending",
          games: games(["Sky Islands", "Mega Obby", "Pet Valley", "Tower Run", "Fruit Seas", "Mine Rush"], 0),
        },
        {
          id: "up-and-coming",
          name: "Up-and-Coming",
          games: games(["Tiny Kingdoms", "Neon Drift", "Garden Grow"], 100),
        },
        {
          id: "top-playing-now",
          name: "Top Playing Now",
          games: games(["Steal An Egg", "Brick Battle", "Doors Below", "Speed Simulator"], 200),
        },
      ];
    }
    case "games_search": {
      await sleep(400);
      const q = String(args.query).trim();
      if (q.length < 2 || q.length > 50) return fail("invalid", "Type 2 to 50 characters to search for a game.");
      const games = CATALOG.filter((n) => n.toLowerCase().includes(q.toLowerCase()))
        .slice(0, 8)
        .map((name, i) => ({
          universeId: 900 + CATALOG.indexOf(name),
          rootPlaceId: 5510028153 + CATALOG.indexOf(name),
          name,
          playing: 80_000 - i * 7_000,
          upVotes: 5_000,
          downVotes: 400,
          iconUrl: art(name),
        }));
      return { games, players: [{ userId: 156, username: "builderman", displayName: "Builderman" }] };
    }
    case "target_place": {
      await sleep(300);
      const t: LaunchTarget = args.target;
      if ("placeId" in t) return t.placeId;
      if (t.kind === "universe") return 4410028153;
      if (t.kind === "followUser" || t.kind === "home") return fail("invalid", "That link doesn't lead to a game.");
      if (!args.accountId) return fail("invalid", "Pick an account first: share links open as an account.");
      return 4410028153;
    }
    default:
      return next(cmd, args);
  }
}
