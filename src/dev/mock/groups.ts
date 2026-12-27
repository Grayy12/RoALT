import type { Group } from "../../api";
import type { GroupDefaults } from "../../bindings/GroupDefaults";

export const NO_DEFAULTS: GroupDefaults = {
  fpsCap: null,
  fullQuality: null,
  launchArgs: null,
  discordMuted: null,
  allowDisconnect: null,
  rejoinSameServer: null,
  client: null,
  muteOnLaunch: null,
};

export const groups: Group[] = [
  { id: 1, name: "main", color: "#C6F432", sortOrder: 0, defaults: NO_DEFAULTS },
  {
    id: 2,
    name: "farm",
    color: "#7AB0FF",
    sortOrder: 1,
    defaults: { ...NO_DEFAULTS, fpsCap: 30, discordMuted: true, muteOnLaunch: true },
  },
  { id: 3, name: "afk", color: "#5FE0C8", sortOrder: 2, defaults: NO_DEFAULTS },
  { id: 4, name: "trade", color: "#FFA05C", sortOrder: 3, defaults: NO_DEFAULTS },
  { id: 5, name: "dev", color: "#B49CFF", sortOrder: 4, defaults: NO_DEFAULTS },
];
