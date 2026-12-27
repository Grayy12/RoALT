import { afterEach, beforeEach, expect, vi } from "vitest";
import {
  buildHandshake,
  concat,
  DIR_PC_TO_VIEWER,
  DIR_VIEWER_TO_PC,
  FRAME_HANDSHAKE,
  generateEphemeralEcdh,
  generateIdentityKeyPair,
  SessionCipher,
  toB64Url,
  uuidToBytes,
  verifyHandshake,
} from "../crypto";
import type { PairedPc } from "../storage";
import { RemoteManager } from "../transport";
import type { RemoteSnapshot } from "../types";

export const PC_ID = "11111111-2222-4333-8444-555555555555";
export const DEVICE_ID = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee";
export const enc = new TextEncoder();
const realSetTimeout = globalThis.setTimeout;
export const tick = () => new Promise((r) => realSetTimeout(r, 0));

export const snapshot: RemoteSnapshot = {
  pcName: "Gaming PC",
  appVersion: "1.3.0",
  role: "control",
  vaultLocked: false,
  windowsLocked: false,
  accounts: [],
  groups: [{ id: 1, name: "Alts" }],
  favourites: [],
  instances: [],
  metrics: [],
  systemUsage: null,
  bulkProgress: null,
  shutdownAt: null,
  crashes: [],
  tuner: null,
  plus: null,
  limited: false,
  features: ["history", "crash", "accountSettings", "rejoinCrashed", "screenshot"],
};

export class FakeWs {
  static OPEN = 1;
  static last: FakeWs;
  readyState = 0;
  binaryType = "";
  sent: (string | Uint8Array)[] = [];
  onopen: (() => void) | null = null;
  onmessage: ((ev: { data: unknown }) => void) | null = null;
  onclose: (() => void) | null = null;

  constructor(readonly url: string) {
    FakeWs.last = this;
  }
  send(data: string | Uint8Array) {
    this.sent.push(data);
  }
  close() {
    this.readyState = 3;
  }
  texts(): Record<string, unknown>[] {
    return this.sent.filter((d): d is string => typeof d === "string").map((d) => JSON.parse(d));
  }
  payloads(): Uint8Array[] {
    return this.sent.filter((d): d is Uint8Array => typeof d !== "string").map((d) => d.slice(17));
  }
  text(msg: Record<string, unknown>) {
    this.onmessage?.({ data: JSON.stringify(msg) });
  }
  binary(payload: Uint8Array) {
    this.onmessage?.({ data: concat(new Uint8Array([1]), uuidToBytes(PC_ID), payload).slice().buffer });
  }
}

export function stubBrowser() {
  beforeEach(() => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });
    vi.stubGlobal("window", globalThis);
    vi.stubGlobal("document", { hidden: false, addEventListener() {}, removeEventListener() {} });
    vi.stubGlobal("requestAnimationFrame", (cb: () => void) => {
      cb();
      return 0;
    });
    vi.stubGlobal("cancelAnimationFrame", () => {});
    vi.stubGlobal("WebSocket", FakeWs);
    vi.stubGlobal("navigator", {});
  });

  afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
  });
}

export async function until(cond: () => boolean) {
  for (let i = 0; i < 500 && !cond(); i++) await tick();
  expect(cond()).toBe(true);
}

export async function settle() {
  for (let i = 0; i < 50; i++) await tick();
}

export async function onlinePc() {
  const pcStatic = await generateIdentityKeyPair();
  const device = await generateIdentityKeyPair();
  const pc: PairedPc = {
    pcId: PC_ID,
    pcName: "Gaming PC",
    pcPubB64: toB64Url(pcStatic.publicKeyRaw),
    roomToken: "t".repeat(43),
    relayUrl: "wss://relay.test/ws/remote",
    role: "control",
    addedAt: 0,
    deviceId: DEVICE_ID,
    keyPair: device.keyPair,
  };
  const mgr = new RemoteManager();
  mgr.setPcs([pc]);
  const ws = FakeWs.last;
  ws.readyState = 1;
  ws.onopen?.();
  ws.text({ t: "pc_online", pcId: PC_ID });
  await until(() => ws.payloads().length === 1);
  const viewerEphem = await verifyHandshake(device.publicKeyRaw, ws.payloads()[0], DIR_VIEWER_TO_PC, PC_ID, DEVICE_ID);
  const pcEphem = await generateEphemeralEcdh();
  ws.binary(
    await buildHandshake(pcStatic.keyPair.privateKey, pcEphem.publicKeyRaw, DIR_PC_TO_VIEWER, PC_ID, DEVICE_ID),
  );
  const cipher = await SessionCipher.derive(
    pcEphem.keyPair.privateKey,
    viewerEphem,
    pcEphem.publicKeyRaw,
    viewerEphem,
    true,
  );
  const sendRaw = async (body: Uint8Array) => ws.binary(await cipher.seal(body));
  const send = (ev: unknown) => sendRaw(concat(new Uint8Array([1]), enc.encode(JSON.stringify(ev))));
  await until(() => ws.payloads().length === 2);
  await send({ t: "snapshot", batch: 1, data: snapshot });
  const rt = () => mgr.getRuntimes()[PC_ID];
  await until(() => rt().status === "online");
  return { mgr, ws, rt, send, sendRaw, pcStatic, device, cipher };
}

export async function opsSince(ws: FakeWs, cipher: SessionCipher, from: number): Promise<unknown[]> {
  const ops: unknown[] = [];
  for (const p of ws.payloads().slice(from)) {
    if (p[0] === FRAME_HANDSHAKE) continue;
    ops.push(JSON.parse(new TextDecoder().decode((await cipher.open(p)).slice(1))).op);
  }
  return ops;
}
