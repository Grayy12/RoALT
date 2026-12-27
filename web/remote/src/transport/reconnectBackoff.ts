const STABLE_MS = 30_000;
const AFTER_STABLE_ATTEMPT = 2;

export function reconnectDelay(attempt: number, random = Math.random): number {
  return Math.round(500 + random() * Math.min(60_000, 2_000 * 2 ** Math.min(attempt, 5)));
}

export function backoffAfterClose(attempt: number, upMs: number): number {
  return upMs >= STABLE_MS ? AFTER_STABLE_ATTEMPT : attempt;
}
