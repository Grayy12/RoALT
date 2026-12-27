import type { Entry } from "../registry";

const LINK = { kind: "link" } as const;
const accounts = { view: "accounts", link: true } as const;

export const LINK_ENTRIES: readonly Entry[] = [
  { id: "acct.main", place: accounts, label: "accounts.detail.main", hint: "accounts.detail.mainHint", control: LINK },
  {
    id: "acct.fullQuality",
    place: accounts,
    label: "accounts.detail.fullQuality",
    hint: "accounts.detail.fullQualityHint",
    control: LINK,
    aliases: ["graphics", "quality"],
  },
  {
    id: "acct.bringBack",
    place: accounts,
    label: "accounts.detail.bringBack",
    hint: "accounts.detail.bringBackHint",
    control: LINK,
    aliases: ["rejoin", "disconnect", "restart"],
  },
  {
    id: "acct.sameServer",
    place: accounts,
    label: "accounts.detail.sameServer",
    hint: "accounts.detail.sameServerHint",
    control: LINK,
    aliases: ["rejoin", "server", "job"],
  },
  {
    id: "acct.discordMuted",
    place: accounts,
    label: "accounts.detail.muteDiscord",
    hint: "accounts.detail.muteDiscordHint",
    control: LINK,
    aliases: ["alerts", "webhook"],
  },
  { id: "acct.launchArgs", place: accounts, label: "accounts.detail.launchArgs", control: LINK, aliases: ["args"] },
  {
    id: "acct.fpsCap",
    place: accounts,
    label: "accounts.detail.fpsCap",
    hint: "accounts.detail.fpsCapHint",
    control: LINK,
    aliases: ["fps"],
  },
  {
    id: "acct.customFlags",
    place: accounts,
    label: "flags.title",
    hint: "flags.accountHint",
    control: LINK,
    aliases: ["fflags", "fastflags", "flags"],
  },
  {
    id: "launch.fpsCap",
    place: { view: "launch", link: true },
    label: "launch.fpsCap",
    hint: "launch.fpsHint",
    control: LINK,
    aliases: ["fps"],
  },
  {
    id: "client.antiAfk",
    place: { view: "dashboard", link: true },
    label: "launch.limits.antiAfkClient",
    control: LINK,
    aliases: ["afk"],
  },
  {
    id: "mods.on",
    place: { view: "mods", link: true },
    when: (c) => c.caps.mods,
    label: "mods.useMods",
    hint: "mods.lead",
    control: LINK,
    aliases: ["mods", "modpack", "textures", "sounds", "sky", "cursor", "font", "bloxstrap"],
  },
];
