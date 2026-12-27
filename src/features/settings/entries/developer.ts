import type { Entry } from "../registry";
import { ACTION, CUSTOM } from "./controls";

const developer = { view: "settings", area: "developer" } as const;

export const DEVELOPER_ENTRIES: readonly Entry[] = [
  {
    id: "mcp",
    place: developer,
    label: "settings.mcp",
    hint: "settings.mcpShort",
    more: "settings.mcpHint",
    field: "mcpAccess",
    control: CUSTOM,
    risk: "remoteInput",
    aliases: ["mcp", "ai", "agent", "claude", "cursor", "llm", "bot"],
  },
  {
    id: "relay",
    place: developer,
    label: "settings.relay",
    hint: "settings.relayShort",
    more: "settings.relayHint",
    control: CUSTOM,
    invalidates: ["remote"],
    aliases: ["relay", "self-host", "server", "wss", "websocket", "custom"],
  },
  {
    id: "remoteDashboard",
    place: { view: "settings", area: "remote" },
    label: "settings.section.remote",
    control: ACTION,
    aliases: ["remote", "phone", "mobile", "web", "dashboard", "roalt.dev", "qr", "pair"],
  },
];
