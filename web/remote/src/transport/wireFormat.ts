export const PROTO = 2;
export const BIN_VERSION = 0x01;
export const BIN_HEADER_LEN = 17;
export const APP_KIND_JSON = 0x01;
export const APP_KIND_PREVIEW = 0x02;
export const APP_KIND_SHOT = 0x04;
export const SHOT_HEADER_LEN = 9;

const KNOWN_EVENTS = new Set([
  "snapshot",
  "accountsUpdated",
  "accountsPage",
  "page",
  "instancesUpdated",
  "metricsUpdated",
  "bulkProgress",
  "rpcResult",
  "notice",
  "webRtcSignal",
]);

export const enc = new TextEncoder();
export const dec = new TextDecoder();

export function isUnknownEvent(raw: unknown): boolean {
  const t = typeof raw === "object" && raw !== null ? (raw as { t?: unknown }).t : undefined;
  return typeof t === "string" && !KNOWN_EVENTS.has(t);
}
