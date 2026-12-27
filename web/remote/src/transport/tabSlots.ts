import { TABS_PER_PC } from "./limits";

type TabSlot = { abort: AbortController; release: (() => void) | null };

export class TabSlots {
  private slots = new Map<string, TabSlot>();
  private closed = false;

  constructor(
    private onFull: (pcId: string) => void,
    private onHeld: (pcId: string) => void,
  ) {}

  has(pcId: string): boolean {
    return this.slots.has(pcId);
  }

  holds(pcId: string): boolean {
    return !!this.slots.get(pcId)?.release;
  }

  isWaiting(pcId: string): boolean {
    return this.slots.get(pcId)?.release === null;
  }

  claim(pcId: string) {
    const slot: TabSlot = { abort: new AbortController(), release: null };
    this.slots.set(pcId, slot);
    const locks = typeof navigator === "undefined" ? undefined : navigator.locks;
    if (!locks) {
      slot.release = () => {};
      return;
    }
    const names = Array.from({ length: TABS_PER_PC }, (_, i) => `roalt-remote/${pcId}/${i}`);
    let misses = 0;
    const take = (lock: Lock | null) => {
      if (slot.abort.signal.aborted) return;
      if (lock) {
        slot.abort.abort();
        return new Promise<void>((release) => this.held(pcId, slot, release));
      }
      if (++misses < TABS_PER_PC) return;
      this.onFull(pcId);
      for (const name of names) locks.request(name, { signal: slot.abort.signal }, take).catch(() => {});
    };
    for (const name of names) locks.request(name, { ifAvailable: true }, take).catch(() => {});
  }

  private held(pcId: string, slot: TabSlot, release: () => void) {
    if (this.closed || this.slots.get(pcId) !== slot) return release();
    slot.release = release;
    this.onHeld(pcId);
  }

  release(pcId: string) {
    const slot = this.slots.get(pcId);
    this.slots.delete(pcId);
    slot?.abort.abort();
    slot?.release?.();
  }

  releaseAll() {
    for (const pcId of [...this.slots.keys()]) this.release(pcId);
  }

  close() {
    this.closed = true;
    this.releaseAll();
  }
}
