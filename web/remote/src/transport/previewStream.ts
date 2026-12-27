import type { PreviewFrame, RemotePreviewTarget } from "../types";
import type { PcRuntime } from "./pcRuntime";
import { PreviewAcks } from "./previewAcks";
import { inFlight, PREVIEW_RETRIES, PREVIEW_RPC_MS, type PreviewTargets } from "./previewTargets";
import { RpcError } from "./rpcError";
import { dec } from "./wireFormat";

type PreviewWatcher = {
  draw: (jpeg: Blob) => Promise<void>;
  busy: boolean;
  next: { jpeg: Blob; seq: number } | null;
};

type PreviewHost = {
  runtime: (pcId: string) => PcRuntime | undefined;
  connected: (pcId: string) => boolean;
  rpc: (pcId: string, cmd: Record<string, unknown>, timeoutMs: number) => Promise<unknown>;
  post: (pcId: string, body: Record<string, unknown>) => Promise<void>;
  strike: (pcId: string) => void;
  emit: () => void;
};

export class PreviewStream {
  private frames = new Map<string, { jpeg: Blob; seq: number }>();
  private watchers = new Map<string, PreviewWatcher>();
  private targets = new Map<string, PreviewTargets>();
  private acks: PreviewAcks;

  constructor(private host: PreviewHost) {
    this.acks = new PreviewAcks((pcId, instanceId, seq) => {
      host.post(pcId, { reqId: 0, op: "previewAck", instanceId, seq }).catch(() => {});
    });
  }

  receive(rt: PcRuntime, pt: Uint8Array) {
    const idLen = pt[1];
    const headerEnd = 2 + idLen + 9;
    if (pt.length < 11 || pt.length < headerEnd) {
      this.host.strike(rt.pc.pcId);
      return;
    }
    const instanceId = dec.decode(pt.slice(2, 2 + idLen));
    const asked = this.targets.get(rt.pc.pcId);
    if (!asked?.keep.has(instanceId)) {
      if (!asked?.recent.has(instanceId) || !inFlight(asked, Date.now())) this.host.strike(rt.pc.pcId);
      return;
    }
    const dv = new DataView(pt.buffer, pt.byteOffset + 2 + idLen, 9);
    const seq = dv.getUint32(0, true);
    const ageMs = dv.getUint32(4, true);
    const status = dv.getUint8(8);
    const jpeg = pt.slice(headerEnd);

    const key = `${rt.pc.pcId}/${instanceId}`;
    const prev = rt.previews[instanceId];
    const picture = jpeg.length > 0 || (status === 1 && !!prev?.picture);
    if (jpeg.length === 0 && !picture) this.frames.delete(key);
    if (!prev || prev.status !== status || prev.picture !== picture) {
      rt.previews = { ...rt.previews, [instanceId]: { instanceId, seq, ageMs, status, picture } };
      this.host.emit();
    }
    if (jpeg.length === 0) return;
    const frame = { jpeg: new Blob([jpeg], { type: "image/jpeg" }), seq };
    this.frames.set(key, frame);
    const watcher = this.watchers.get(key);
    if (!watcher) {
      this.acks.ack(rt.pc.pcId, instanceId, seq);
      return;
    }
    watcher.next = frame;
    void this.drain(rt.pc.pcId, instanceId, watcher);
  }

  private async drain(pcId: string, instanceId: string, watcher: PreviewWatcher) {
    if (watcher.busy) return;
    watcher.busy = true;
    while (watcher.next) {
      const { jpeg, seq } = watcher.next;
      watcher.next = null;
      await watcher.draw(jpeg).catch(() => {});
      this.acks.ack(pcId, instanceId, seq);
    }
    watcher.busy = false;
  }

  watch(pcId: string, instanceId: string, draw: (jpeg: Blob) => Promise<void>): () => void {
    const key = `${pcId}/${instanceId}`;
    const watcher: PreviewWatcher = { draw, busy: false, next: null };
    this.watchers.set(key, watcher);
    const last = this.frames.get(key);
    if (last) void draw(last.jpeg).catch(() => {});
    return () => {
      if (this.watchers.get(key) === watcher) this.watchers.delete(key);
    };
  }

  setTargets(pcId: string, targets: RemotePreviewTarget[]) {
    const keep = new Set(targets.map((t) => t.instanceId));
    const prev = this.targets.get(pcId);
    const now = Date.now();
    const recent = new Set(prev?.keep);
    if (prev && inFlight(prev, now)) for (const id of prev.recent) recent.add(id);
    const asked: PreviewTargets = {
      keep,
      recent,
      changedAt: prev && !prev.confirmed ? prev.changedAt : now,
      confirmed: false,
    };
    this.targets.set(pcId, asked);
    const rt = this.host.runtime(pcId);
    if (rt) {
      const next: Record<string, PreviewFrame> = {};
      for (const [id, p] of Object.entries(rt.previews)) {
        if (keep.has(id)) next[id] = p;
        else this.frames.delete(`${pcId}/${id}`);
      }
      rt.previews = next;
    }
    this.askFor(pcId, targets, asked, 0);
  }

  private askFor(pcId: string, targets: RemotePreviewTarget[], asked: PreviewTargets, attempt: number) {
    const current = () => this.targets.get(pcId) === asked;
    const confirm = () => {
      asked.confirmed = true;
      asked.changedAt = Date.now();
    };
    this.host.rpc(pcId, { op: "subscribePreviews", targets }, PREVIEW_RPC_MS).then(
      () => current() && confirm(),
      (err: unknown) => {
        if (!current()) return;
        const rt = this.host.runtime(pcId);
        if (err instanceof RpcError && err.code === "previews_off") {
          confirm();
          if (rt && !rt.previewsOff) {
            rt.previewsOff = true;
            this.host.emit();
          }
          return;
        }
        if (attempt + 1 >= PREVIEW_RETRIES || !this.host.connected(pcId)) return confirm();
        window.setTimeout(() => current() && this.askFor(pcId, targets, asked, attempt + 1), 1_000 * 2 ** attempt);
      },
    );
  }

  forget(pcId: string) {
    for (const key of this.frames.keys()) if (key.startsWith(`${pcId}/`)) this.frames.delete(key);
    this.targets.delete(pcId);
    this.acks.forget(pcId);
  }

  stop() {
    this.acks.stop();
    this.frames.clear();
    this.watchers.clear();
  }
}
