import { PREVIEW_ACKS_PER_SEC } from "./limits";

type PendingAck = { seq: number; timer: number };

export class PreviewAcks {
  private pending = new Map<string, PendingAck>();
  private budgets = new Map<string, { tokens: number; at: number }>();

  constructor(private send: (pcId: string, instanceId: string, seq: number) => void) {}

  ack(pcId: string, instanceId: string, seq: number) {
    const key = `${pcId}/${instanceId}`;
    const pending = this.pending.get(key);
    if (pending) {
      pending.seq = Math.max(pending.seq, seq);
      return;
    }
    const wait = this.wait(pcId);
    if (wait === 0) {
      this.send(pcId, instanceId, seq);
      return;
    }
    const ack: PendingAck = {
      seq,
      timer: window.setTimeout(() => {
        this.pending.delete(key);
        this.ack(pcId, instanceId, ack.seq);
      }, wait),
    };
    this.pending.set(key, ack);
  }

  private wait(pcId: string): number {
    const now = Date.now();
    const b = this.budgets.get(pcId) ?? { tokens: PREVIEW_ACKS_PER_SEC, at: now };
    b.tokens = Math.min(PREVIEW_ACKS_PER_SEC, b.tokens + ((now - b.at) / 1000) * PREVIEW_ACKS_PER_SEC);
    b.at = now;
    this.budgets.set(pcId, b);
    if (b.tokens < 1) return Math.max(1, Math.ceil(((1 - b.tokens) / PREVIEW_ACKS_PER_SEC) * 1000));
    b.tokens -= 1;
    return 0;
  }

  forget(pcId: string) {
    this.budgets.delete(pcId);
  }

  stop() {
    for (const ack of this.pending.values()) window.clearTimeout(ack.timer);
    this.pending.clear();
  }
}
