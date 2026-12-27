import {
  deriveManualPairKeys,
  deriveQrPairKey,
  fromB64Url,
  generateEphemeralEcdh,
  PAIR_MODE_MANUAL,
  PAIR_MODE_QR,
  pairCommit,
  pairTranscript,
  toB64Url,
} from "../crypto";
import { newDeviceIdentity } from "../storage";
import { doneMessage, readPairAck, sealDeviceBinding } from "./pairingMessages";
import { pairOverRelay, type PairFlow, type PairTask } from "./pairingRelay";

const PAIR_ID_RE = /^[0-9a-f]{16,64}$/;
const QR_SECRET_RE = /^[A-Za-z0-9_-]{43}$/;
const EMPTY = new Uint8Array();

export async function qrPairFlow(
  relayUrl: string,
  pairId: string,
  secretB64: string,
  label: string,
): Promise<PairFlow> {
  if (!PAIR_ID_RE.test(pairId) || !QR_SECRET_RE.test(secretB64))
    throw new Error("This QR link is not valid. Open a fresh QR code in RoALT.");
  const pairKey = await deriveQrPairKey(fromB64Url(secretB64), pairId);
  const device = await newDeviceIdentity();
  const nonce = crypto.getRandomValues(new Uint8Array(32));
  const transcript = await pairTranscript(PAIR_MODE_QR, pairId, EMPTY, EMPTY, nonce);
  const blob = await sealDeviceBinding(pairKey, pairId, transcript, device, label);
  return {
    first: { pairId, msg: { mode: "qr", nonceB64: toB64Url(nonce), blob } },
    step: async (outer) => {
      if (outer.mode !== "ack" || typeof outer.blob !== "string") return null;
      const pc = await readPairAck(pairKey, pairId, outer.blob, transcript, device, relayUrl);
      return { pc, pairId, pairKey, done: () => doneMessage(pairKey, pairId, transcript, pc) };
    },
  };
}

export function pairWithQr(relayUrl: string, pairId: string, secretB64: string, label: string): PairTask {
  return pairOverRelay(
    relayUrl,
    {
      notFound: "Pairing session not found. Open a fresh QR code in RoALT.",
      rateLimited: "Too many attempts. Wait a minute and try again.",
    },
    () => qrPairFlow(relayUrl, pairId, secretB64, label),
    () => null,
  );
}

export function pairWithManualCode(
  relayUrl: string,
  manualCode: string,
  label: string,
  onSas: (sas: string) => void,
): PairTask {
  let shownSas: string | null = null;
  return pairOverRelay(
    relayUrl,
    {
      notFound: "Invalid pairing code — check RoALT Settings → Remote.",
      rateLimited: "Too many pairing attempts on the relay right now. Try again in a minute, or scan the QR code.",
    },
    async () => {
      const device = await newDeviceIdentity();
      const ephem = await generateEphemeralEcdh();
      const nonce = crypto.getRandomValues(new Uint8Array(32));
      const commit = await pairCommit(ephem.publicKeyRaw, nonce);
      let session: { pairId: string; pairKey: CryptoKey; transcript: Uint8Array } | null = null;
      return {
        first: { pairId: manualCode.trim(), msg: { mode: "manual_commit", commitB64: toB64Url(commit) } },
        step: async (outer, join) => {
          if (outer.mode === "manual_challenge" && !session) {
            const pairId = typeof outer.pairId === "string" ? outer.pairId : "";
            const pcEphem = typeof outer.pcEphemPubB64 === "string" ? fromB64Url(outer.pcEphemPubB64) : EMPTY;
            if (!PAIR_ID_RE.test(pairId) || pcEphem.length !== 65) throw new Error("Malformed challenge");
            const transcript = await pairTranscript(PAIR_MODE_MANUAL, pairId, pcEphem, ephem.publicKeyRaw, nonce);
            const { pairKey, sas } = await deriveManualPairKeys(ephem.keyPair.privateKey, pcEphem, transcript);
            const blob = await sealDeviceBinding(pairKey, pairId, transcript, device, label);
            session = { pairId, pairKey, transcript };
            join(pairId, {
              mode: "manual_reveal",
              ephemPubB64: toB64Url(ephem.publicKeyRaw),
              nonceB64: toB64Url(nonce),
              blob,
            });
            shownSas = sas;
            onSas(sas);
            return null;
          }
          if (outer.mode === "ack" && session && typeof outer.blob === "string") {
            const { pairId, pairKey, transcript } = session;
            const pc = await readPairAck(pairKey, pairId, outer.blob, transcript, device, relayUrl);
            return { pc, pairId, pairKey, done: () => doneMessage(pairKey, pairId, transcript, pc) };
          }
          return null;
        },
      };
    },
    () => shownSas,
  );
}
