import { parseScreenshot } from "../validate";
import { MAX_SHOT_PARTS, SHOT_MS } from "./limits";
import { SHOT_BROKEN } from "./problemTexts";
import { SHOT_HEADER_LEN } from "./wireFormat";

interface IncomingShot {
  wanted: number | null;
  add(part: number, bytes: Uint8Array<ArrayBuffer>): void;
  fail(why: Error): void;
}

export class IncomingShots {
  private shots = new Map<string, IncomingShot>();

  accept(pcId: string, pt: Uint8Array) {
    const dv = new DataView(pt.buffer, pt.byteOffset, SHOT_HEADER_LEN);
    this.shots.get(`${pcId}:${dv.getUint32(1, true)}`)?.add(dv.getUint16(5, true), pt.slice(SHOT_HEADER_LEN));
  }

  failAll(why: string, prefix = "") {
    for (const [key, shot] of this.shots) if (key.startsWith(prefix)) shot.fail(new Error(why));
  }

  async receive(key: string, ask: () => Promise<unknown>): Promise<Blob> {
    const parts = new Map<number, Uint8Array<ArrayBuffer>>();
    let timer = 0;
    try {
      const arrived = new Promise<void>((resolve, reject) => {
        timer = window.setTimeout(() => reject(new Error(SHOT_BROKEN)), SHOT_MS);
        this.shots.set(key, {
          wanted: null,
          add(part, bytes) {
            if (part < MAX_SHOT_PARTS) parts.set(part, bytes);
            if (parts.size === this.wanted) resolve();
          },
          fail: reject,
        });
      });
      arrived.catch(() => {});
      const info = parseScreenshot(await ask());
      const shot = this.shots.get(key);
      if (!shot || info.parts < 1 || info.parts > MAX_SHOT_PARTS) throw new Error(SHOT_BROKEN);
      shot.wanted = info.parts;
      if (parts.size !== info.parts) await arrived;
      const jpeg = new Blob(
        Array.from({ length: info.parts }, (_, i) => parts.get(i) ?? new Uint8Array()),
        { type: "image/jpeg" },
      );
      if (jpeg.size !== info.bytes) throw new Error(SHOT_BROKEN);
      return jpeg;
    } finally {
      window.clearTimeout(timer);
      this.shots.delete(key);
    }
  }
}
