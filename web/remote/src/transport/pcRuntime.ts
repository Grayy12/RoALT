import type { PairedPc } from "../storage";
import type { PcConnStatus, PreviewFrame, RemoteFeature, RemoteSnapshot } from "../types";

export type PcRuntime = {
  pc: PairedPc;
  status: PcConnStatus;
  snapshot: RemoteSnapshot | null;
  previews: Record<string, PreviewFrame>;
  lastNotice: { error: boolean; message: string; at: number } | null;
  problem: string | null;
  previewsOff: boolean;
};

export const HELD_STATUSES: ReadonlySet<PcConnStatus> = new Set(["tooManyTabs", "paused", "deviceBusy", "needsPlus"]);

export function isFree(rt: PcRuntime | undefined): boolean {
  return rt?.snapshot?.plus?.tier === "free";
}

export function has(rt: PcRuntime | undefined, feature: RemoteFeature): boolean {
  return !!rt?.snapshot?.features?.includes(feature);
}
