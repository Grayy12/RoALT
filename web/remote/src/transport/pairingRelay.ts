import { fromB64Url, toB64Url } from "../crypto";
import type { PairedPc } from "../storage";
import { RELAY_PING_MS } from "./limits";
import { isEnrolledBlob } from "./pairingMessages";
import { dec, enc, PROTO } from "./wireFormat";

const PAIR_TIMEOUT_MS = 120_000;
const PAIR_CONFIRM_MS = 60_000;
const CHECK_FAILED = "Pairing check failed. Start a fresh pairing in RoALT.";
const PAIR_CLOSED = "RoALT closed this pairing before it finished. Start a fresh pairing in RoALT.";
const PAIR_EXPIRED = "Pairing code expired. Start a fresh pairing in RoALT.";

type PairOuter = { mode?: unknown; pairId?: unknown; pcEphemPubB64?: unknown; blob?: unknown };
type PairJoin = (pairId: string, msg: Record<string, unknown>) => void;
type PairAccepted = { pc: PairedPc; pairId: string; pairKey: CryptoKey; done: () => Promise<Record<string, unknown>> };
export type PairFlow = {
  first: { pairId: string; msg: Record<string, unknown> };
  step: (outer: PairOuter, join: PairJoin) => Promise<PairAccepted | null>;
};
export type PairOffer = { pc: PairedPc; sas: string | null; confirm: () => Promise<PairedPc> };
export type PairTask = { promise: Promise<PairOffer>; cancel: () => void };

type PairTexts = { notFound: string; rateLimited: string };

function pairErrText(code: string | undefined, texts: PairTexts): string {
  if (code === "rate_limited") return texts.rateLimited;
  if (code === "expired") return PAIR_EXPIRED;
  if (code === "closed") return PAIR_CLOSED;
  if (code === "busy") return "Another device is already using this pairing code. Start a fresh pairing in RoALT.";
  return texts.notFound;
}

export function pairOverRelay(
  relayUrl: string,
  texts: PairTexts,
  prepare: () => Promise<PairFlow>,
  sasOf: () => string | null,
): PairTask {
  let finish: ((err: Error) => void) | null = null;
  let cancelled = false;

  const promise = prepare().then(
    (flow) =>
      new Promise<PairOffer>((resolve, reject) => {
        if (cancelled) return reject(new Error("Cancelled"));
        const ws = new WebSocket(relayUrl);
        let done = false;
        let offered: PairAccepted | null = null;
        let enrolled: { resolve: (pc: PairedPc) => void; reject: (err: Error) => void } | null = null;
        let failure: Error | null = null;
        let chain = Promise.resolve();
        const join: PairJoin = (pairId, msg) => {
          if (ws.readyState !== WebSocket.OPEN) return;
          ws.send(
            JSON.stringify({ t: "pair_join", proto: PROTO, pairId, data: toB64Url(enc.encode(JSON.stringify(msg))) }),
          );
        };
        const end = (err: Error | null, pc?: PairedPc) => {
          if (done) return;
          done = true;
          window.clearTimeout(timeout);
          window.clearInterval(keepalive);
          ws.close();
          failure = err;
          if (!offered) reject(err ?? new Error(CHECK_FAILED));
          else if (enrolled && pc) enrolled.resolve(pc);
          else if (enrolled) enrolled.reject(err ?? new Error(CHECK_FAILED));
        };
        finish = end;
        const timedOut = () => end(new Error("Pairing timed out. Start a fresh pairing in RoALT."));
        let deadline = Date.now() + PAIR_TIMEOUT_MS;
        let timeout = window.setTimeout(timedOut, PAIR_TIMEOUT_MS);
        const keepalive = window.setInterval(() => {
          if (ws.readyState === WebSocket.OPEN) ws.send(JSON.stringify({ t: "ping" }));
        }, RELAY_PING_MS);

        const confirm = () =>
          new Promise<PairedPc>((res, rej) => {
            if (done || !offered) return rej(failure ?? new Error(CHECK_FAILED));
            if (enrolled) return rej(new Error("Already confirming"));
            enrolled = { resolve: res, reject: rej };
            const accepted = offered;
            void accepted.done().then(
              (msg) => join(accepted.pairId, msg),
              (err: unknown) => end(err instanceof Error ? err : new Error(CHECK_FAILED)),
            );
          });

        const onRelayText = async (raw: string) => {
          const msg = JSON.parse(raw) as { t?: string; data?: unknown; code?: string };
          if (msg.t === "pair_err") return end(new Error(pairErrText(msg.code, texts)));
          if (msg.t === "err" && msg.code === "upgrade_required")
            return end(new Error("This dashboard is out of date. Reload the page to update it."));
          if (msg.t !== "pair_msg" || typeof msg.data !== "string") return;
          const outer = JSON.parse(dec.decode(fromB64Url(msg.data))) as PairOuter;
          if (outer.mode === "denied") return end(new Error("Pairing was denied on the PC."));
          if (outer.mode === "closed") return end(new Error(PAIR_CLOSED));
          if (outer.mode === "expired") return end(new Error(PAIR_EXPIRED));
          if (outer.mode === "aborted") {
            return end(
              new Error(
                "RoALT stopped this pairing: another device used the code, or the request was changed on the way. Start a fresh pairing in RoALT.",
              ),
            );
          }
          if (outer.mode === "enrolled") {
            if (!offered || !enrolled) return;
            if (await isEnrolledBlob(offered.pairKey, offered.pairId, outer.blob)) end(null, offered.pc);
            else end(new Error(CHECK_FAILED));
            return;
          }
          if (offered) return;
          const accepted = await flow.step(outer, join);
          if (accepted) {
            offered = accepted;
            deadline = Math.max(deadline, Date.now() + PAIR_CONFIRM_MS);
            window.clearTimeout(timeout);
            timeout = window.setTimeout(timedOut, deadline - Date.now());
            resolve({ pc: accepted.pc, sas: sasOf(), confirm });
          }
        };

        ws.onopen = () => join(flow.first.pairId, flow.first.msg);
        ws.onerror = () => end(new Error(`Could not reach relay (${relayUrl}).`));
        ws.onclose = () => end(new Error("Lost the connection to the relay. Try again."));
        ws.onmessage = (ev) => {
          if (typeof ev.data !== "string") return;
          const raw = ev.data;
          chain = chain.then(() => onRelayText(raw)).catch(() => end(new Error(CHECK_FAILED)));
        };
      }),
  );

  return {
    promise,
    cancel: () => {
      cancelled = true;
      finish?.(new Error("Cancelled"));
    },
  };
}
