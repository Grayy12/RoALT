import { emit } from "@tauri-apps/api/event";
import { DEMO } from "./previewFlags";
import { settings } from "./settings";

export const APP_VERSION: string = import.meta.env.APP_VERSION;
export const NEXT_VERSION = APP_VERSION.replace(/^(\d+)\.(\d+)\..*$/, (_, a, b) => `${a}.${Number(b) + 1}.0`);

export let appUpdate: string | null = null;
export const setAppUpdate = (next: string | null) => {
  appUpdate = next;
};

setTimeout(() => {
  if (DEMO || !settings.selfUpdate) return;
  appUpdate = NEXT_VERSION;
  void emit("app://update", { current: APP_VERSION, available: appUpdate });
}, 10_000);
