import type { GameRule } from "../../api";
import { settings } from "./settings";

export let gameRules: GameRule[] = [];
export const setGameRules = (next: GameRule[]) => {
  gameRules = next;
};

const PERF_KEYS = [
  "fpsCap",
  "lowGraphics",
  "lighterRendering",
  "renderFlags",
  "minimizeOnLaunch",
  "muteOnLaunch",
  "microWidth",
  "microHeight",
  "tinyOnLaunch",
  "memRestartMb",
  "memThrottle",
  "trimEveryMin",
  "autoSpread",
  "fairCap",
  "adaptive",
  "gpu",
] as const;

export function perfProfile(previewFps: number) {
  const s: Record<string, unknown> = {};
  for (const k of PERF_KEYS) s[k] = settings[k];
  return JSON.stringify(
    { format: "roalt-performance", version: 1, exportedAt: Date.now(), settings: { ...s, previewFps } },
    null,
    2,
  );
}

export function perfParse(text: string): Record<string, unknown> | string {
  const refused = "This isn't a RoALT performance profile.";
  let file: { format?: unknown; version?: number; settings?: Record<string, unknown> };
  try {
    file = JSON.parse(text);
  } catch {
    return refused;
  }
  if (file?.format !== "roalt-performance") return refused;
  if ((file.version ?? 0) > 1) return "This profile was made by a newer RoALT; update RoALT first.";
  const p = file.settings ?? {};
  const fps = p.fpsCap as number | undefined;
  if (fps && (fps < 5 || fps > 360)) return "The FPS cap must be 0 (off) or 5 to 360.";
  const mem = p.memRestartMb as number | undefined;
  if (mem && mem < 512) return "The memory limit must be 0 (off) or 512 to 65 536 MB.";
  const out: Record<string, unknown> = {};
  for (const k of PERF_KEYS) if (p[k] !== undefined && p[k] !== null) out[k] = p[k];
  if ([5, 15, 30, 60].includes(p.previewFps as number)) out.previewFps = p.previewFps;
  return out;
}
