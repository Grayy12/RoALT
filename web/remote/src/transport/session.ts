import { buildHandshake, DIR_VIEWER_TO_PC, generateEphemeralEcdh, type SessionCipher } from "../crypto";
import type { PairedPc } from "../storage";

export type SessionState = {
  pc: PairedPc;
  ephemPriv: CryptoKey;
  ephemPubRaw: Uint8Array;
  handshake: Uint8Array;
  cipher: SessionCipher | null;
  badEvents: { since: number; count: number };
  lastRx: number;
};

export async function newSession(pc: PairedPc): Promise<SessionState> {
  const ephem = await generateEphemeralEcdh();
  const handshake = await buildHandshake(
    pc.keyPair.privateKey,
    ephem.publicKeyRaw,
    DIR_VIEWER_TO_PC,
    pc.pcId,
    pc.deviceId,
  );
  return {
    pc,
    ephemPriv: ephem.keyPair.privateKey,
    ephemPubRaw: ephem.publicKeyRaw,
    handshake,
    cipher: null,
    badEvents: { since: 0, count: 0 },
    lastRx: Date.now(),
  };
}
