import type { Entry } from "../registry";
import { ACTION, CUSTOM } from "./controls";

const data = { view: "settings", area: "data" } as const;

export const DATA_ENTRIES: readonly Entry[] = [
  {
    id: "dataFolder",
    place: data,
    label: "settings.dataFolder",
    control: ACTION,
    aliases: ["folder", "path", "appdata", "logs", "move"],
  },
  {
    id: "backup",
    place: data,
    label: "settings.backup",
    hint: "settings.backupHint",
    control: ACTION,
    aliases: ["export", "import", "restore"],
  },
  {
    id: "config",
    place: data,
    label: "settings.config",
    hint: "settings.configHint",
    control: ACTION,
    aliases: ["export", "import", "share", "json", "second pc", "copy settings"],
  },
  {
    id: "autoBackup",
    place: data,
    label: "settings.autoBackup",
    hint: "settings.autoBackupHint",
    more: "settings.autoBackupMore",
    control: ACTION,
    aliases: ["schedule", "automatic", "onedrive", "rotation", "restore"],
  },
  {
    id: "cache",
    place: data,
    label: "settings.cache",
    more: "settings.cacheHint",
    field: "cacheMinutes",
    control: { kind: "number", min: 1, max: 1440, unit: "settings.unit.minutes", short: "settings.unit.min" },
    aliases: ["info", "refresh"],
  },
  {
    id: "cleanLogs",
    place: data,
    label: "settings.cleanLogs",
    more: "settings.cleanLogsHint",
    field: "cleanLogs",
    control: CUSTOM,
    aliases: ["logs", "disk", "space"],
  },
  {
    id: "browserData",
    place: data,
    label: "settings.browserData",
    hint: "settings.browserDataShort",
    more: "settings.browserDataHint",
    control: ACTION,
    aliases: ["captcha", "webview", "reset"],
  },
];
