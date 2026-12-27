import { RESYNC_MAX_MS, RESYNC_MIN_MS } from "./limits";

export class SnapshotRequests {
  private resyncs = new Map<string, { at: number; wait: number }>();
  private timers = new Map<string, number>();

  constructor(private ask: (pcId: string) => void) {}

  schedule(pcId: string) {
    if (this.timers.has(pcId)) return;
    const last = this.resyncs.get(pcId);
    const due = last ? last.at + last.wait - Date.now() : 0;
    if (due <= 0) return this.request(pcId);
    const timer = window.setTimeout(() => {
      this.timers.delete(pcId);
      this.request(pcId);
    }, due);
    this.timers.set(pcId, timer);
  }

  private request(pcId: string) {
    const now = Date.now();
    const last = this.resyncs.get(pcId);
    const wait = last && now - last.at < RESYNC_MAX_MS * 2 ? Math.min(last.wait * 2, RESYNC_MAX_MS) : RESYNC_MIN_MS;
    this.resyncs.set(pcId, { at: now, wait });
    this.ask(pcId);
  }

  cancel(pcId: string) {
    window.clearTimeout(this.timers.get(pcId));
    this.timers.delete(pcId);
  }

  cancelAll() {
    for (const pcId of [...this.timers.keys()]) this.cancel(pcId);
  }
}
