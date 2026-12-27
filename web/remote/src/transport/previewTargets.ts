const PREVIEW_GRACE_MS = 2_000;
export const PREVIEW_RETRIES = 5;
export const PREVIEW_RPC_MS = 8_000;
const PREVIEW_ASK_MS = PREVIEW_GRACE_MS + PREVIEW_RETRIES * PREVIEW_RPC_MS + (2 ** (PREVIEW_RETRIES - 1) - 1) * 1_000;

export type PreviewTargets = { keep: Set<string>; recent: Set<string>; changedAt: number; confirmed: boolean };

export function inFlight(t: PreviewTargets, now: number): boolean {
  return now - t.changedAt < (t.confirmed ? PREVIEW_GRACE_MS : PREVIEW_ASK_MS);
}
