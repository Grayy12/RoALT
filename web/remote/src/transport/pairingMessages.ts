import {
  DIR_PC_TO_VIEWER,
  DIR_VIEWER_TO_PC,
  fromB64Url,
  openPairBlob,
  sealPairBlob,
  signDeviceBinding,
  toB64Url,
  verifyPcBinding,
} from "../crypto";
import { devicesReplacedBy, loadPairedPcs, whyNotStored, type DeviceIdentity, type PairedPc } from "../storage";
import { cleanName } from "../validate";
import { MAX_PC_NAME } from "./limits";
import { dec, enc } from "./wireFormat";

const UUID_RE = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;
const ROOM_TOKEN_RE = /^[A-Za-z0-9_-]{43}$/;
const B64URL_RE = /^[A-Za-z0-9_-]+$/;

export async function readPairAck(
  pairKey: CryptoKey,
  pairId: string,
  blob: string,
  transcript: Uint8Array,
  device: DeviceIdentity,
  relayUrl: string,
): Promise<PairedPc> {
  const ack = JSON.parse(dec.decode(await openPairBlob(pairKey, DIR_PC_TO_VIEWER, pairId, blob))) as Record<
    string,
    unknown
  >;
  const str = (v: unknown) => (typeof v === "string" ? v : "");
  const pcId = str(ack.pcId);
  const pcName = cleanName(str(ack.pcName));
  const pcPubB64 = str(ack.pcPubB64);
  const roomToken = str(ack.roomToken);
  const sigB64 = str(ack.sigB64);
  if (
    !UUID_RE.test(pcId) ||
    !pcName ||
    [...pcName].length > MAX_PC_NAME ||
    !ROOM_TOKEN_RE.test(roomToken) ||
    !B64URL_RE.test(pcPubB64) ||
    !B64URL_RE.test(sigB64)
  ) {
    throw new Error("Malformed pairing ack");
  }
  if (!(await verifyPcBinding(fromB64Url(pcPubB64), transcript, pcId, device.deviceId, fromB64Url(sigB64)))) {
    throw new Error("PC signature invalid");
  }
  return {
    pcId,
    pcName,
    pcPubB64,
    roomToken,
    relayUrl,
    role: ack.role === "control" ? "control" : "readonly",
    addedAt: Date.now(),
    deviceId: device.deviceId,
    keyPair: device.keyPair,
  };
}

export async function isEnrolledBlob(pairKey: CryptoKey, pairId: string, blob: unknown): Promise<boolean> {
  if (typeof blob !== "string") return false;
  try {
    const inner = JSON.parse(dec.decode(await openPairBlob(pairKey, DIR_PC_TO_VIEWER, pairId, blob))) as {
      mode?: unknown;
    } | null;
    return inner?.mode === "enrolled";
  } catch {
    return false;
  }
}

export async function sealDeviceBinding(
  pairKey: CryptoKey,
  pairId: string,
  transcript: Uint8Array,
  device: DeviceIdentity,
  label: string,
): Promise<string> {
  const sig = await signDeviceBinding(device.keyPair.privateKey, transcript, device.deviceId, device.publicKeyRaw);
  const body = { deviceId: device.deviceId, devicePubB64: toB64Url(device.publicKeyRaw), label, sigB64: toB64Url(sig) };
  return sealPairBlob(pairKey, DIR_VIEWER_TO_PC, pairId, enc.encode(JSON.stringify(body)));
}

export async function doneMessage(
  pairKey: CryptoKey,
  pairId: string,
  transcript: Uint8Array,
  pc: PairedPc,
): Promise<Record<string, unknown>> {
  const stored = await loadPairedPcs();
  const refusal = whyNotStored(stored, pc);
  if (refusal) throw new Error(refusal);
  const proof: Record<string, unknown> = { mode: "done" };
  try {
    proof.replaces = await Promise.all(
      devicesReplacedBy(stored, pc).map(async (old) => {
        const oldPub = new Uint8Array(await crypto.subtle.exportKey("raw", old.keyPair.publicKey));
        const sig = await signDeviceBinding(old.keyPair.privateKey, transcript, old.deviceId, oldPub);
        return { deviceId: old.deviceId, sigB64: toB64Url(sig) };
      }),
    );
  } catch (err) {
    console.warn("remote: could not prove the old pairings; the PC keeps listing them", err);
  }
  return {
    mode: "done",
    blob: await sealPairBlob(pairKey, DIR_VIEWER_TO_PC, pairId, enc.encode(JSON.stringify(proof))),
  };
}
