import type { Ctx, Entry } from "../registry";
import { SHORTCUTS } from "../shortcuts";

const shortcuts = { view: "settings", area: "shortcuts" } as const;
const keyHint = (c: Ctx) => (c.caps.globalHotkeys ? "settings.globalKeyHint" : "settings.globalKeyHintWayland");

export const GLOBAL_KEY_ENTRIES: readonly Entry[] = [
  {
    id: "keyToggle",
    place: shortcuts,
    label: "settings.keyToggle",
    hint: keyHint,
    field: "toggleHotkey",
    control: { kind: "hotkey" },
    aliases: ["hotkey", "global", "tray", "show", "hide"],
  },
  {
    id: "keyTile",
    place: shortcuts,
    when: (c) => c.caps.windowControl,
    label: "dashboard.tile",
    hint: keyHint,
    field: "tileHotkey",
    control: { kind: "hotkey" },
    aliases: ["hotkey", "global", "tile", "windows"],
  },
  {
    id: "keyTiny",
    place: shortcuts,
    when: (c) => c.caps.windowControl,
    label: "dashboard.tileMicro",
    hint: keyHint,
    field: "tinyHotkey",
    control: { kind: "hotkey" },
    aliases: ["hotkey", "global", "tile", "tiny", "small", "windows"],
  },
  {
    id: "keyMinimize",
    place: shortcuts,
    when: (c) => c.caps.windowControl,
    label: "dashboard.minimizeAll",
    hint: keyHint,
    field: "minimizeHotkey",
    control: { kind: "hotkey" },
    aliases: ["hotkey", "global", "minimize"],
  },
  {
    id: "keyRestore",
    place: shortcuts,
    when: (c) => c.caps.windowControl,
    label: "dashboard.restoreAll",
    hint: keyHint,
    field: "restoreHotkey",
    control: { kind: "hotkey" },
    aliases: ["hotkey", "global", "restore", "show", "unminimize"],
  },
  {
    id: "keyNextClient",
    place: shortcuts,
    when: (c) => c.caps.windowControl,
    label: "settings.keyNextClient",
    hint: keyHint,
    field: "nextClientHotkey",
    control: { kind: "hotkey" },
    aliases: ["hotkey", "global", "cycle", "switch", "next", "alt tab"],
  },
  {
    id: "keyPrevClient",
    place: shortcuts,
    when: (c) => c.caps.windowControl,
    label: "settings.keyPrevClient",
    hint: keyHint,
    field: "prevClientHotkey",
    control: { kind: "hotkey" },
    aliases: ["hotkey", "global", "cycle", "switch", "previous", "alt tab"],
  },
];

export const KEY_ENTRIES: readonly Entry[] = SHORTCUTS.map((s) => ({
  id: `key.${s.id}`,
  place: { view: "settings", area: "shortcuts" },
  label: s.label,
  control: { kind: "shortcut", combo: s.combo },
  aliases: ["shortcut", "hotkey", s.combo.toLowerCase()],
}));
