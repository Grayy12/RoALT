import { sleep } from "./clock";
import { fail, type Args, type NextHandler } from "./commandHandler";
import { instances } from "./instances";
import { settings } from "./settings";

let webhook: { id: string; token: string } | null = null;
const WEBHOOK =
  /^https:\/\/(?:(?:ptb|canary)\.)?discord(?:app)?\.com\/api\/webhooks\/(\d{1,25})\/([A-Za-z0-9_-]{1,128})$/;
const discordStatus = () => ({ configured: webhook !== null, webhook: webhook && `…${webhook.id.slice(-4)}` });

export async function handleDiscord(cmd: string, args: Args, next: NextHandler): Promise<unknown> {
  switch (cmd) {
    case "discord_get":
      return discordStatus();
    case "discord_set": {
      await sleep(300);
      const url = String(args.url ?? "").trim();
      if (!url) {
        webhook = null;
        return discordStatus();
      }
      const m = WEBHOOK.exec(url);
      if (!m) return fail("invalid", "Paste a Discord webhook URL: https://discord.com/api/webhooks/<id>/<token>.");
      webhook = { id: m[1], token: m[2] };
      return discordStatus();
    }
    case "discord_test":
      await sleep(700);
      if (!webhook) return fail("invalid", "Set a webhook first.");
      if (webhook.token.includes("deleted"))
        return fail("invalid", "Discord refused the webhook; it may have been deleted. Paste a new one.");
      return null;
    case "rpc_preview": {
      const r = settings.discordRpc;
      const playing = instances.some((i) => i.state === "inGame");
      const shown = settings.discordPresence && (playing || !r.onlyInGame);
      const idle = (a: string, b: string) => (!playing && a.trim() ? a : b.trim() ? b : null);
      const details =
        idle(r.idleDetails, r.customDetails) ??
        (playing ? (r.showGame ? "Playing Blox Fruits" : "Playing a Roblox game") : "Idling");
      const state = idle(r.idleState, r.customState) ?? (r.showCount ? `Running ${instances.length} alts` : null);
      const own = [
        [r.button1Label, r.button1Url],
        [r.button2Label, r.button2Url],
      ]
        .filter(([l, u]) => l.trim() && u.startsWith("https://"))
        .map(([l]) => l);
      const image =
        r.image === "none" ? null : r.image === "custom" && r.imageUrl.startsWith("https://") ? r.imageUrl : "roalt";
      return {
        shown,
        activity: r.activity,
        statusText: r.statusText,
        details: shown ? details : "",
        state: shown ? state : null,
        image: shown ? image : null,
        imageText: r.imageText || "RoALT · Managing Roblox alts",
        elapsed: r.showElapsed,
        buttons: shown && r.showButtons ? (own.length ? own : ["Get RoALT", "Join Discord"]) : [],
      };
    }
    default:
      return next(cmd, args);
  }
}
