import { t, type Key } from "../../i18n";
import type { View } from "../../app/navigation";
import type { AntiAfk, DiscordEvents, DiscordRpc, PlatformCaps, Settings, VaultStatus } from "../../api";
import type { MemThrottle } from "../../bindings/MemThrottle";
import type { RenderFlags } from "../../bindings/RenderFlags";
import type { TunerSettings } from "../../bindings/TunerSettings";
import type { RiskKey } from "./risk";
import { AREAS, ROW_IDS, type SettingsArea } from "./areas";
import { GOALS, UNPLACED } from "./goals";
import { ABOUT_ENTRIES } from "./entries/about";
import { APPEARANCE_ENTRIES } from "./entries/appearance";
import { DATA_ENTRIES } from "./entries/data";
import { DEVELOPER_ENTRIES } from "./entries/developer";
import { LAUNCHING_ENTRIES } from "./entries/launching";
import { LINK_ENTRIES } from "./entries/links";
import { SECURITY_ENTRIES } from "./entries/security";
import { KEY_ENTRIES } from "./entries/shortcuts";
import { PERFORMANCE_ENTRIES } from "../performance/entries";
import { DISCORD_ENTRIES } from "../discord/entries";

export type Place =
  | { view: "settings"; area: SettingsArea; group?: Key }
  | { view: "discord"; group?: Key }
  | { view: Extract<View, "accounts" | "launch" | "dashboard" | "mods">; link: true };

export type Ctx = {
  s: Settings;
  vault: VaultStatus;
  background: boolean;
  gpus: boolean;
  caps: PlatformCaps;
  qa: boolean;
};
export type Dyn = Key | ((c: Ctx) => Key);
export type Label = Key | { key: Key; params: Record<string, string | number> } | { text: string };

export type Field =
  | Exclude<
      keyof Settings,
      "antiAfk" | "discord" | "discordRpc" | "adaptive" | "memThrottle" | "renderFlags" | "remote" | "tuner"
    >
  | `tuner.${keyof TunerSettings}`
  | `antiAfk.${keyof AntiAfk}`
  | `discord.${keyof DiscordEvents}`
  | `discordRpc.${keyof DiscordRpc}`
  | `memThrottle.${keyof MemThrottle}`
  | "adaptive.enabled"
  | `adaptive.background.${"cpuCap" | "eco" | "trimEveryMin"}`
  | `renderFlags.${keyof RenderFlags}`
  | "vault.mode"
  | "local:sounds"
  | "local:motion"
  | "local:previewFps";

type Units = { unit: Label; short: Label };
export type Control =
  | { kind: "switch" }
  | {
      kind: "segmented";
      label?: Key;
      options: readonly { value: string | number; label: Label; title?: Label }[];
      mono?: boolean;
    }
  | { kind: "select"; options: readonly { value: string; label: Label; lang?: string }[] }
  | ({ kind: "number"; min: number; max: number; step?: number; scale?: number } & Units)
  | ({ kind: "offOrValue"; min: number; max: number; step?: number; on: number } & Units)
  | { kind: "text"; placeholder: Key; size: "sm" | "md" | "lg" }
  | { kind: "hotkey" }
  | { kind: "shortcut"; combo: string }
  | { kind: "custom" }
  | { kind: "action" }
  | { kind: "link" };

export type Entry = {
  id: string;
  place: Place;
  label: Key;
  hint?: Dyn;
  more?: Dyn | readonly Dyn[];
  moreWhen?: (c: Ctx) => boolean;
  field?: Field | readonly Field[];
  control: Control;
  parent?: string;
  when?: (c: Ctx) => boolean;
  fallback?: string;
  invalidates?: readonly ("multi" | "values" | "market" | "remote")[];
  aliases?: readonly string[];
  risk?: RiskKey;
};

export const ENTRIES: readonly Entry[] = [
  ...LAUNCHING_ENTRIES,
  ...APPEARANCE_ENTRIES,
  ...SECURITY_ENTRIES,
  ...DEVELOPER_ENTRIES,
  ...DATA_ENTRIES,
  ...ABOUT_ENTRIES,
  ...PERFORMANCE_ENTRIES,
  ...DISCORD_ENTRIES,
  ...LINK_ENTRIES,
  ...KEY_ENTRIES,
];

const BY_ID = new Map(ENTRIES.map((e) => [e.id, e]));
const KIDS = new Map<string, Entry[]>();
for (const e of ENTRIES) if (e.parent) KIDS.set(e.parent, [...(KIDS.get(e.parent) ?? []), e]);

export function entry(id: string): Entry {
  const e = BY_ID.get(id);
  if (!e) throw new Error(`No setting "${id}" in the registry`);
  return e;
}

export const childrenOf = (id: string): readonly Entry[] => KIDS.get(id) ?? [];

export const shown = (e: Entry, c: Ctx): boolean => (!e.when || e.when(c)) && (!e.parent || shown(entry(e.parent), c));

export const say = (l: Label) => (typeof l === "string" ? t(l) : "key" in l ? t(l.key, l.params) : l.text);
export const dyn = (d: Dyn, c: Ctx) => t(typeof d === "function" ? d(c) : d);
export const paragraphs = (e: Entry, c: Ctx) =>
  (e.more === undefined || e.moreWhen?.(c) === false ? [] : typeof e.more === "object" ? e.more : [e.more]).map((d) =>
    dyn(d, c),
  );

if (import.meta.env.DEV) {
  if (BY_ID.size !== ENTRIES.length) console.warn("settings registry: two entries share an id");
  for (const e of ENTRIES)
    for (const ref of [e.parent, e.fallback])
      if (ref && !BY_ID.has(ref)) console.warn(`settings registry: "${e.id}" points at "${ref}", which isn't an entry`);
  for (const a of AREAS)
    for (const id of a.groups.flatMap((g) => g.ids)) {
      const e = BY_ID.get(id);
      if (e?.place.view !== "settings" || e.place.area !== a.id)
        console.warn(
          `settings: AREAS lists "${id}" in ${a.id}, but the registry ${e ? "places it elsewhere" : "has no such entry"}`,
        );
    }
  const listed = new Set(AREAS.flatMap((a) => a.groups.flatMap((g) => g.ids)));
  for (const e of ENTRIES)
    if (e.place.view === "settings" && !e.parent && !listed.has(e.id))
      console.warn(`settings: "${e.id}" is placed in ${e.place.area}, but AREAS doesn't list it`);
  if (UNPLACED.length) console.warn(`settings goals: no goal lists ${UNPLACED.join(", ")} (shown under the last goal)`);
  const seen = new Set<string>();
  const rows = new Set(ROW_IDS);
  for (const g of GOALS) {
    for (const id of [...g.start, ...g.tune]) {
      if (!rows.has(id)) console.warn(`settings goals: "${g.id}" lists "${id}", which isn't a row of Settings`);
      if (seen.has(id)) console.warn(`settings goals: "${id}" is in two goals (its row would be drawn twice)`);
      seen.add(id);
    }
    for (const id of g.links)
      if (!BY_ID.has(id)) console.warn(`settings goals: "${g.id}" links to "${id}", which isn't an entry`);
  }
}
