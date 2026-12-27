import type { RobuxTransaction } from "../../bindings/RobuxTransaction";
import { accounts, find } from "./accounts";
import { MIN, now, sleep } from "./clock";
import { fail, type Args, type NextHandler } from "./commandHandler";
import { holdings, holdingsOf, LIMITEDS, ROLI, valueOf } from "./limiteds";
import { settings } from "./settings";

const robuxLine = (what: string, who: string, amount: number, hoursAgo: number, pending = false): RobuxTransaction => ({
  created: new Date(now - hoursAgo * 60 * MIN).toISOString(),
  amount,
  what,
  who,
  pending,
});

export async function handleWallet(cmd: string, args: Args, next: NextHandler): Promise<unknown> {
  switch (cmd) {
    case "market_items":
      await sleep(300);
      return settings.rolimonsValues
        ? { fetchedAt: Date.now() - 4 * MIN, items: Object.entries(ROLI).map(([id, r]) => [Number(id), r]) }
        : null;
    case "asset_thumbnails":
      return [];
    case "account_value": {
      const a = find(args.id);
      if (!a) return fail("notFound", "Not found.");
      if (args.refresh) {
        await sleep(700 + (a.id % 5) * 250);
        if (a.status !== "valid") return fail("cookieInvalid", "The cookie is no longer valid.");
        holdings.set(a.id, { fetchedAt: Date.now(), items: holdingsOf(a) });
      }
      const h = holdings.get(a.id);
      return h ? valueOf(h) : null;
    }
    case "accounts_values":
      return accounts
        .filter((a) => (args.ids as number[]).includes(a.id))
        .map((a) => {
          const h = holdings.get(a.id);
          return [a.id, h ? valueOf(h) : null];
        });
    case "player_value": {
      await sleep(args.refresh ? 1500 : 900);
      if (args.userId === 2) return { private: true, busy: false, value: null };
      const items = LIMITEDS.filter((_, i) => (i + args.userId) % 3 === 0).map(([assetId, name, rap]) => ({
        assetId,
        name,
        rap,
        copies: 1,
      }));
      return { private: false, busy: false, value: valueOf({ fetchedAt: Date.now(), items }) };
    }
    case "robux_totals":
      await sleep(350);
      return args.accountId === 5
        ? fail("roblox", "Roblox didn't answer. Try again.")
        : { incoming: 1250, outgoing: -430, pending: 75 };
    case "robux_transactions":
      await sleep(450);
      return args.kind === "purchase"
        ? [
            robuxLine("Sparkle Time Fedora", "Roblox", -250, 6),
            robuxLine("VIP pass", "Sky Islands", -150, 30),
            robuxLine("Speed coil", "obby_queen", -30, 80),
          ]
        : args.kind === "sale"
          ? [robuxLine("Donation pass", "nova_builds", 70, 3, true), robuxLine("Donation pass", "pixel_pat", 35, 50)]
          : [];
    default:
      return next(cmd, args);
  }
}
