import type { RemoteEvent } from "../types";
import { RpcError, rpcErrText } from "./rpcError";

type PendingRpc = {
  resolve: (data: unknown) => void;
  reject: (err: Error) => void;
  timer: number;
};

type RpcResult = Extract<RemoteEvent, { t: "rpcResult" }>;

function randomReqId(): number {
  return crypto.getRandomValues(new Uint32Array(1))[0];
}

export class PendingRpcs {
  private pending = new Map<string, PendingRpc>();

  freeReqId(pcId: string): number {
    let reqId = randomReqId();
    while (reqId === 0 || this.pending.has(`${pcId}:${reqId}`)) reqId = randomReqId();
    return reqId;
  }

  wait<T>(key: string, timeoutMs: number): Promise<T> {
    return new Promise<T>((resolve, reject) => {
      const timer = window.setTimeout(() => {
        this.pending.delete(key);
        reject(new Error("Command timed out"));
      }, timeoutMs);
      this.pending.set(key, { resolve: resolve as (d: unknown) => void, reject, timer });
    });
  }

  settle(key: string, ev: RpcResult) {
    const p = this.pending.get(key);
    if (p) {
      window.clearTimeout(p.timer);
      this.pending.delete(key);
      if (ev.ok) p.resolve(ev.data);
      else p.reject(new RpcError(rpcErrText(ev.code, ev.error), ev.code ?? null));
    }
  }

  drop(key: string) {
    const p = this.pending.get(key);
    if (p) window.clearTimeout(p.timer);
    this.pending.delete(key);
  }

  rejectAll(why: string, prefix = "") {
    for (const [key, p] of this.pending) {
      if (!key.startsWith(prefix)) continue;
      window.clearTimeout(p.timer);
      this.pending.delete(key);
      p.reject(new Error(why));
    }
  }
}
