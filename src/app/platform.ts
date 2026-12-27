import { useSyncExternalStore } from "react";
import type { PlatformCaps } from "../api";

export const WINDOWS_CAPS: PlatformCaps = {
  os: "windows",
  multiInstance: true,
  livePreviews: true,
  overlayThumbs: true,
  windowControl: true,
  windowMinResize: true,
  antiAfk: true,
  remoteInput: true,
  cpuHardCap: true,
  ecoMode: true,
  coreAffinity: true,
  cpus: [],
  memoryTrim: true,
  perClientMute: true,
  frameTiming: true,
  gpuLanes: true,
  bandwidthLimit: true,
  mods: true,
  ramImport: true,
  osBiometric: true,
  osKeyring: true,
  spendLockStrict: true,
  desktopShortcuts: true,
  jumpList: true,
  systemShutdown: true,
  bootChecks: true,
  launchCard: true,
  globalHotkeys: true,
};

export const MACOS_CAPS: PlatformCaps = {
  os: "macos",
  multiInstance: true,
  livePreviews: true,
  overlayThumbs: false,
  windowControl: true,
  windowMinResize: false,
  antiAfk: true,
  remoteInput: true,
  cpuHardCap: false,
  ecoMode: true,
  coreAffinity: false,
  cpus: [],
  memoryTrim: false,
  perClientMute: false,
  frameTiming: false,
  gpuLanes: false,
  bandwidthLimit: false,
  mods: false,
  ramImport: false,
  osBiometric: true,
  osKeyring: true,
  spendLockStrict: false,
  desktopShortcuts: true,
  jumpList: false,
  systemShutdown: true,
  bootChecks: false,
  launchCard: false,
  globalHotkeys: true,
};

export const LINUX_CAPS: PlatformCaps = {
  os: "linux",
  multiInstance: true,
  livePreviews: true,
  overlayThumbs: false,
  windowControl: true,
  windowMinResize: false,
  antiAfk: true,
  remoteInput: true,
  cpuHardCap: false,
  ecoMode: true,
  coreAffinity: true,
  cpus: [],
  memoryTrim: false,
  perClientMute: true,
  frameTiming: false,
  gpuLanes: false,
  bandwidthLimit: false,
  mods: false,
  ramImport: false,
  osBiometric: false,
  osKeyring: true,
  spendLockStrict: false,
  desktopShortcuts: true,
  jumpList: false,
  systemShutdown: true,
  bootChecks: false,
  launchCard: false,
  globalHotkeys: true,
};

function initialCaps(): PlatformCaps {
  if (typeof navigator !== "undefined") {
    const ua = navigator.platform || navigator.userAgent;
    if (/Mac/i.test(ua)) return MACOS_CAPS;
    if (/Linux/i.test(ua)) return LINUX_CAPS;
  }
  return WINDOWS_CAPS;
}

export function drawsWithoutGpu(): boolean {
  return typeof window !== "undefined" && (window as { __ROALT_WITHOUT_GPU?: boolean }).__ROALT_WITHOUT_GPU === true;
}

let cachedCaps: PlatformCaps = initialCaps();

// https://bugs.webkit.org/show_bug.cgi?id=324730
export function viewTransitionsDisabled(): boolean {
  return cachedCaps.os === "linux";
}

const listeners = new Set<() => void>();

export function getCachedCaps(): PlatformCaps {
  return cachedCaps;
}

export function setCachedCaps(next: PlatformCaps): void {
  if (cachedCaps === next) return;
  cachedCaps = next;
  for (const fn of listeners) fn();
}

export function subscribeCaps(fn: () => void): () => void {
  listeners.add(fn);
  return () => listeners.delete(fn);
}

export function isMac(caps: PlatformCaps = cachedCaps): boolean {
  return caps.os === "macos";
}

export function useIsMac(): boolean {
  return useSyncExternalStore(
    subscribeCaps,
    () => cachedCaps.os === "macos",
    () => false,
  );
}

export function usePlatformOs(): PlatformCaps["os"] {
  return useSyncExternalStore(
    subscribeCaps,
    () => cachedCaps.os,
    () => "windows",
  );
}

const MAC_KEY: Record<string, string> = {
  Ctrl: "⌘",
  Alt: "⌥",
  Shift: "⇧",
  Delete: "⌫",
};

export function formatShortcutKey(key: string, mac = isMac()): string {
  return mac ? (MAC_KEY[key] ?? key) : key;
}

export function formatShortcut(combo: string, mac = isMac()): string {
  if (!mac) return combo;
  return combo
    .split("+")
    .map((k) => formatShortcutKey(k, true))
    .join("+");
}
