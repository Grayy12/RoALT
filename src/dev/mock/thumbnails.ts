import type { Instance } from "../../api";

export const ghosts = new Set<string>();
let thumbSeq = 0;
type FakeShot = { seq: number; w: number; h: number; rgba: Uint8ClampedArray; at: number };
export const shots = new Map<string, FakeShot>();
export const previewForced = new Map<string, "pending" | "unsupported" | "stale" | "minimized">();
(window as unknown as { mockPreview: typeof previewForced }).mockPreview = previewForced;

export function thumbReply(i: Instance, status: number, known: number, shot?: FakeShot) {
  const pixels = shot && shot.seq !== known ? shot.rgba : null;
  const buf = new ArrayBuffer(24 + (pixels?.length ?? 0));
  const head = new DataView(buf);
  head.setUint32(0, shot?.w ?? 0, true);
  head.setUint32(4, shot?.h ?? 0, true);
  head.setUint32(8, status, true);
  head.setUint32(12, ghosts.has(i.id) ? 1 : 0, true);
  head.setUint32(16, shot?.seq ?? 0, true);
  head.setUint32(20, shot ? Date.now() - shot.at : 0, true);
  if (pixels) new Uint8ClampedArray(buf, 24).set(pixels);
  return buf;
}
export function fakeShot(i: Instance, w: number): FakeShot {
  const h = Math.round((w * 3) / 4);
  const px = new Uint8ClampedArray(w * h * 4);
  const shift = (Date.now() / 40 + i.accountId * 60) % w;
  for (let y = 0; y < h; y++)
    for (let x = 0; x < w; x++) {
      const o = (y * w + x) * 4;
      const ground = y > h * 0.62;
      const block = !ground && Math.abs(((x + shift) % w) - w / 2) < w / 14 && y > h * 0.45;
      px[o] = ground ? 70 : block ? 200 : 110 + (y / h) * 80;
      px[o + 1] = ground ? 150 : block ? 60 : 170 + (y / h) * 60;
      px[o + 2] = ground ? 70 : block ? 60 : 240;
      px[o + 3] = 255;
    }
  return { seq: ++thumbSeq, w, h, rgba: px, at: Date.now() };
}
