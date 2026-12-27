import { APP_VERSION, NEXT_VERSION } from "./appUpdate";
import { sleep } from "./clock";
import type { Args, NextHandler } from "./commandHandler";
import { DEMO, preview } from "./previewFlags";
import { settings } from "./settings";

export async function handleNews(cmd: string, args: Args, next: NextHandler): Promise<unknown> {
  switch (cmd) {
    case "news": {
      if (!settings.news) return { items: [], failed: [] };
      await sleep(700);
      const at = (hours: number) => new Date(Date.now() - hours * 3_600_000).toISOString();
      const release = (v: string, hours: number, notes: string) => ({
        id: `roalt:${v}`,
        source: "roalt",
        title: `RoALT ${v}`,
        summary: notes,
        url: `https://github.com/inspectsoftware/RoALT/releases/tag/v${v}`,
        published: at(hours),
        version: v,
      });
      const forum = (id: number, title: string, hours: number, summary: string) => ({
        id: `devforum:${id}`,
        source: "devforum",
        title,
        summary,
        url: `https://devforum.roblox.com/t/topic/${id}`,
        published: at(hours),
        version: null,
      });
      const month = new Date().toISOString().slice(0, 7);
      return {
        items: [
          ...(DEMO
            ? []
            : [
                release(
                  NEXT_VERSION,
                  3,
                  "## New\n- **A redesigned app**: the island, client cards, Home tabs and a searchable Settings.\n- Export cookies from Accounts.\n- Private servers: change their settings, or buy one.\n\n## Fixed\n- Tooltips no longer jump to the corner of the window.\n- Switching to the side layout no longer flashes the tab strip.\n- The Performance icon sits centred.\n\nNo Authenticode signature yet.",
                ),
              ]),
          forum(
            9001,
            "Studio MCP Server Updates: Open Cloud Access in Your MCP Client",
            5,
            "Key Takeaways MCP now has full access to Open Cloud; connected agents can help you manage your game beyond building…",
          ),
          forum(
            9002,
            "PlayerCharacterDestroyBehavior Will Be Default on November 11",
            9,
            "Hi Creators, What’s Changing We introduced PlayerCharacterDestroyBehavior as an opt-in property almost three years ago…",
          ),
          forum(9003, "Release Notes for 745", 200, ""),
          release(APP_VERSION, 72, "## Fixes\n- **Anti-AFK now really keeps clients online.**"),
          {
            id: `newsroom:${month}/the-hollow`,
            source: "newsroom",
            title: "The Hollow: New Platform-Wide Survival Event for Halloween",
            summary: "",
            url: "https://about.roblox.com/newsroom",
            published: month,
            version: null,
          },
        ],
        failed: [],
      };
    }
    case "online_ping":
      return !DEMO && settings.onlineCount ? { online: 1284, playing: 5120 } : null;
    case "extras": {
      const stances =
        preview.get("stances") === "changed" ? { multi: { level: "yourCall", url: null, changed: "2099-01-01" } } : {};
      return DEMO || preview.get("sponsor") === "none"
        ? { sponsor: null, supporters: [], stances }
        : {
            sponsor: { name: "Example Host", text: "Cloud PCs that run more alts than yours can. From $5 a month." },
            supporters: ["nova", "kit", "studio_nova"],
            stances,
          };
    }
    default:
      return next(cmd, args);
  }
}
