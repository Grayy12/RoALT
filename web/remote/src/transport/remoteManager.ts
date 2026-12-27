import {
  bytesToUuid,
  concat,
  DIR_PC_TO_VIEWER,
  FRAME_DATA,
  FRAME_HANDSHAKE,
  fromB64Url,
  SessionCipher,
  uuidToBytes,
  verifyHandshake,
} from "../crypto";
import type { PairedPc } from "../storage";
import type { RemoteEvent, RemotePreviewTarget } from "../types";
import { cleanName, parseEvent } from "../validate";
import { IncomingShots } from "./incomingShots";
import {
  BAD_EVENT_WINDOW_MS,
  HANDSHAKE_WAIT_MS,
  HIDDEN_CLOSE_MS,
  LIVENESS_PING_MS,
  MAX_BAD_EVENTS,
  MAX_PC_NAME,
  MAX_QUEUED_FRAMES,
  MAX_STRIKES,
  RELAY_PING_MS,
  REPLACED_AGAIN_MS,
  RESUBSCRIBE_DELAY_MS,
  SESSION_SILENCE_MS,
  SHOT_MS,
  STRIKE_WINDOW_MS,
} from "./limits";
import { ALL_LISTS, appendPage, withPage, type ListName } from "./listPages";
import { HELD_STATUSES, isFree, type PcRuntime } from "./pcRuntime";
import { PendingRpcs } from "./pendingRpcs";
import { PreviewStream } from "./previewStream";
import { BAD_DATA, BAD_HANDSHAKE, LIST_GAP, MISBEHAVING, PC_FULL, REPLACED } from "./problemTexts";
import { backoffAfterClose, reconnectDelay } from "./reconnectBackoff";
import { newSession, type SessionState } from "./session";
import { SnapshotRequests } from "./snapshotRequests";
import { TabSlots } from "./tabSlots";
import {
  APP_KIND_JSON,
  APP_KIND_PREVIEW,
  APP_KIND_SHOT,
  BIN_HEADER_LEN,
  BIN_VERSION,
  dec,
  enc,
  isUnknownEvent,
  PROTO,
  SHOT_HEADER_LEN,
} from "./wireFormat";

export type RelayIssue = { code: string; at: number };

type InboundQueue = { chain: Promise<void>; queued: number };
type Strikes = { since: number; count: number };

export class RemoteManager {
  private sockets = new Map<string, WebSocket>();
  private reconnectTimers = new Map<string, number>();
  private reconnectAttempts = new Map<string, number>();
  private openedAt = new Map<string, number>();
  private pingTimers = new Map<string, number>();
  private sessions = new Map<string, SessionState>();
  private runtimes = new Map<string, PcRuntime>();
  private pendingRpcs = new PendingRpcs();
  private shots = new IncomingShots();
  private pcs: PairedPc[] = [];
  private watched: string | null = null;
  private closed = false;
  private upgradeRequired = false;
  private relayIssue: RelayIssue | null = null;
  private inbound = new Map<string, InboundQueue>();
  private outbound = new Map<string, Promise<void>>();
  private strikes = new Map<string, Strikes>();
  private handshakeTimers = new Map<string, number>();
  private handshakeTries = new Map<string, number>();
  private resubscribeTimers = new Map<string, number>();
  private restarting = new Set<string>();
  private heldUntilOnline = new Set<string>();
  private listBatches = new Map<string, Partial<Record<ListName, number>>>();
  private idleRelays = new Set<string>();
  private snapshotRequests = new SnapshotRequests((pcId) => {
    this.post(pcId, { reqId: 0, op: "requestSnapshot" }).catch(() => {});
  });
  private hiddenTimer = 0;
  private ended = new Set<string>();
  private replacedAt = new Map<string, number>();
  private listeners = new Set<() => void>();
  private emitFrame = 0;
  private previews = new PreviewStream({
    runtime: (pcId) => this.runtimes.get(pcId),
    connected: (pcId) => !!this.sessions.get(pcId)?.cipher,
    rpc: (pcId, cmd, timeoutMs) => this.rpc(pcId, cmd, timeoutMs),
    post: (pcId, body) => this.post(pcId, body),
    strike: (pcId) => this.strike(pcId),
    emit: () => this.emit(),
  });
  private tabSlots = new TabSlots(
    (pcId) => this.tabSlotsFull(pcId),
    (pcId) => this.tabSlotHeld(pcId),
  );
  private livenessTimer: number;

  constructor() {
    this.livenessTimer = window.setInterval(() => this.pingSessions(), LIVENESS_PING_MS);
    document.addEventListener("visibilitychange", this.onVisibility);
  }

  subscribe(fn: () => void): () => void {
    this.listeners.add(fn);
    return () => this.listeners.delete(fn);
  }

  private emit() {
    if (this.emitFrame || this.closed) return;
    this.emitFrame = window.requestAnimationFrame(() => {
      this.emitFrame = 0;
      for (const fn of this.listeners) fn();
    });
  }

  getRuntimes(): Record<string, PcRuntime> {
    const out: Record<string, PcRuntime> = {};
    for (const [id, rt] of this.runtimes) out[id] = rt;
    return out;
  }

  isUpgradeRequired(): boolean {
    return this.upgradeRequired;
  }

  getRelayIssue(): RelayIssue | null {
    return this.relayIssue;
  }

  watch(pcId: string) {
    this.watched = pcId;
    const rt = this.runtimes.get(pcId);
    if (rt?.status !== "needsPlus") return;
    rt.status = "connecting";
    this.emit();
    const ws = this.sockets.get(rt.pc.relayUrl);
    if (ws?.readyState === WebSocket.OPEN) this.sendSubscriptions(rt.pc.relayUrl, ws);
  }

  setPcs(pcs: PairedPc[]) {
    this.pcs = pcs;
    const next = new Map(pcs.map((p) => [p.pcId, p]));
    for (const [id, rt] of [...this.runtimes]) {
      const repaired = next.get(id);
      if (repaired?.deviceId === rt.pc.deviceId) continue;
      const ws = this.sockets.get(rt.pc.relayUrl);
      if (repaired && ws?.readyState === WebSocket.OPEN) ws.send(JSON.stringify({ t: "unsubscribe", pcId: id }));
      if (!repaired) this.tabSlots.release(id);
      this.previews.forget(id);
      this.rejectPending(id);
      this.runtimes.delete(id);
      this.sessions.delete(id);
      this.inbound.delete(id);
      this.outbound.delete(id);
      this.strikes.delete(id);
      this.clearHandshakeTimer(id);
      this.snapshotRequests.cancel(id);
      this.handshakeTries.delete(id);
      this.ended.delete(id);
      this.replacedAt.delete(id);
      this.heldUntilOnline.delete(id);
      this.listBatches.delete(id);
    }
    for (const pc of pcs) {
      const existing = this.runtimes.get(pc.pcId);
      if (existing) {
        existing.pc = pc;
      } else {
        if (!this.tabSlots.has(pc.pcId)) this.tabSlots.claim(pc.pcId);
        const status = this.tabSlots.isWaiting(pc.pcId) ? "tooManyTabs" : "connecting";
        this.runtimes.set(pc.pcId, {
          pc,
          status,
          snapshot: null,
          previews: {},
          lastNotice: null,
          problem: null,
          previewsOff: false,
        });
      }
    }

    const neededRelays = new Set(pcs.map((p) => p.relayUrl));
    for (const [relay, ws] of this.sockets) {
      if (!neededRelays.has(relay)) {
        ws.close();
        this.sockets.delete(relay);
        this.clearTimers(relay);
      } else if (ws.readyState === WebSocket.OPEN) {
        this.sendSubscriptions(relay, ws);
      }
    }
    for (const relay of neededRelays) {
      if (!this.sockets.has(relay) && !this.reconnectTimers.has(relay)) this.connectRelay(relay);
    }
    this.emit();
  }

  destroy() {
    this.closed = true;
    window.cancelAnimationFrame(this.emitFrame);
    window.clearInterval(this.livenessTimer);
    window.clearTimeout(this.hiddenTimer);
    document.removeEventListener("visibilitychange", this.onVisibility);
    for (const relay of [...this.sockets.keys()]) {
      this.sockets.get(relay)?.close();
      this.clearTimers(relay);
    }
    for (const relay of [...this.reconnectTimers.keys()]) this.clearTimers(relay);
    for (const pcId of [...this.handshakeTimers.keys()]) this.clearHandshakeTimer(pcId);
    this.snapshotRequests.cancelAll();
    this.tabSlots.close();
    this.previews.stop();
    this.sockets.clear();
    this.pendingRpcs.rejectAll("Disconnected");
    this.shots.failAll("Disconnected");
  }

  private onVisibility = () => {
    if (this.closed) return;
    window.clearTimeout(this.hiddenTimer);
    if (document.hidden) {
      this.hiddenTimer = window.setTimeout(() => {
        if (!document.hidden) return;
        for (const ws of this.sockets.values()) ws.close();
        this.tabSlots.releaseAll();
      }, HIDDEN_CLOSE_MS);
      return;
    }
    for (const pc of this.pcs)
      if (!this.tabSlots.has(pc.pcId) && !this.ended.has(pc.pcId)) this.tabSlots.claim(pc.pcId);
    for (const relay of new Set(this.pcs.map((p) => p.relayUrl))) {
      const ws = this.sockets.get(relay);
      if (ws?.readyState === WebSocket.OPEN) {
        this.sendSubscriptions(relay, ws);
        continue;
      }
      if (ws) continue;
      window.clearTimeout(this.reconnectTimers.get(relay));
      this.reconnectTimers.delete(relay);
      this.connectRelay(relay);
    }
  };

  private pingSessions() {
    const now = Date.now();
    for (const [pcId, sess] of [...this.sessions]) {
      if (!sess.cipher) continue;
      if (now - sess.lastRx > SESSION_SILENCE_MS) this.sessionLost(pcId);
      else this.post(pcId, { reqId: 0, op: "ping" }).catch(() => {});
    }
  }

  private sessionLost(pcId: string) {
    const rt = this.runtimes.get(pcId);
    this.sessions.delete(pcId);
    this.rejectPending(pcId);
    this.restarting.add(pcId);
    if (!rt) return;
    rt.status = "connecting";
    this.emit();
    this.resubscribe(rt.pc.relayUrl);
    this.armRetry(pcId);
  }

  private clearTimers(relay: string) {
    const rt = this.reconnectTimers.get(relay);
    if (rt) window.clearTimeout(rt);
    this.reconnectTimers.delete(relay);
    const pt = this.pingTimers.get(relay);
    if (pt) window.clearInterval(pt);
    this.pingTimers.delete(relay);
    window.clearTimeout(this.resubscribeTimers.get(relay));
    this.resubscribeTimers.delete(relay);
  }

  private connectRelay(relay: string, delayMs = 0) {
    if (this.closed || this.upgradeRequired) return;
    if (delayMs > 0) {
      const t = window.setTimeout(() => {
        this.reconnectTimers.delete(relay);
        if (!this.sockets.has(relay) && this.pcs.some((p) => p.relayUrl === relay)) this.connectRelay(relay, 0);
      }, delayMs);
      this.reconnectTimers.set(relay, t);
      return;
    }
    if (document.hidden) return;

    const ws = new WebSocket(relay);
    ws.binaryType = "arraybuffer";
    this.sockets.set(relay, ws);

    ws.onopen = () => {
      this.openedAt.set(relay, Date.now());
      this.sendSubscriptions(relay, ws);
      const pt = window.setInterval(() => {
        if (ws.readyState === WebSocket.OPEN) ws.send(JSON.stringify({ t: "ping" }));
      }, RELAY_PING_MS);
      this.pingTimers.set(relay, pt);
    };

    ws.onmessage = (ev) => {
      const data: unknown = ev.data;
      if (typeof data === "string") this.onText(ws, data);
      else if (data instanceof ArrayBuffer) this.onBinary(ws, new Uint8Array(data));
    };

    ws.onclose = () => {
      if (this.sockets.get(relay) !== ws) return;
      this.clearTimers(relay);
      const upMs = Date.now() - (this.openedAt.get(relay) ?? Date.now());
      const idle = this.idleRelays.delete(relay);
      this.sockets.delete(relay);
      this.openedAt.delete(relay);
      for (const pc of this.pcs.filter((p) => p.relayUrl === relay)) {
        this.sessions.delete(pc.pcId);
        this.inbound.delete(pc.pcId);
        this.heldUntilOnline.delete(pc.pcId);
        this.handshakeTries.delete(pc.pcId);
        this.clearHandshakeTimer(pc.pcId);
        this.rejectPending(pc.pcId);
        const rt = this.runtimes.get(pc.pcId);
        if (rt && !HELD_STATUSES.has(rt.status)) rt.status = "offline";
      }
      this.emit();
      if (!this.closed && this.pcs.some((p) => p.relayUrl === relay)) {
        const previous = this.reconnectAttempts.get(relay) ?? 0;
        const attempt = idle ? previous : backoffAfterClose(previous, upMs);
        this.reconnectAttempts.set(relay, attempt + 1);
        this.connectRelay(relay, reconnectDelay(attempt));
      }
    };
  }

  private sendSubscriptions(relay: string, ws: WebSocket) {
    const mine = this.pcs.filter((p) => p.relayUrl === relay && !this.ended.has(p.pcId) && this.tabSlots.holds(p.pcId));
    mine.sort((a, b) => Number(b.pcId === this.watched) - Number(a.pcId === this.watched));
    ws.send(
      JSON.stringify({
        t: "subscribe",
        proto: PROTO,
        pcs: mine.map((p) => ({
          pcId: p.pcId,
          deviceId: p.deviceId,
          roomToken: p.roomToken,
          ...(this.restarting.delete(p.pcId) ? { restart: true } : {}),
        })),
      }),
    );
    for (const p of mine)
      if (!this.handshakeTimers.has(p.pcId) && this.runtimes.get(p.pcId)?.status !== "online") this.armRetry(p.pcId);
  }

  private tabSlotsFull(pcId: string) {
    const rt = this.runtimes.get(pcId);
    if (rt) {
      rt.status = "tooManyTabs";
      this.emit();
    }
  }

  private tabSlotHeld(pcId: string) {
    const rt = this.runtimes.get(pcId);
    if (!rt) return;
    if (rt.status === "tooManyTabs") {
      rt.status = "connecting";
      this.emit();
    }
    if (this.sockets.get(rt.pc.relayUrl)?.readyState === WebSocket.OPEN) this.resubscribe(rt.pc.relayUrl);
  }

  private enqueue(pcId: string, job: () => Promise<void> | void, droppable: boolean) {
    let q = this.inbound.get(pcId);
    if (!q) {
      q = { chain: Promise.resolve(), queued: 0 };
      this.inbound.set(pcId, q);
    }
    if (droppable && q.queued >= MAX_QUEUED_FRAMES) return;
    const queue = q;
    queue.queued++;
    queue.chain = queue.chain
      .then(job)
      .catch((err) => console.error("remote: bad relay frame", err))
      .finally(() => queue.queued--);
  }

  private onText(ws: WebSocket, raw: string) {
    let msg: { t?: string; pcId?: string; code?: string };
    try {
      msg = JSON.parse(raw);
    } catch {
      return;
    }
    if (msg.t === "err") {
      if (msg.code === "no_purpose") {
        for (const [relay, socket] of this.sockets) if (socket === ws) this.idleRelays.add(relay);
        return;
      }
      this.onRelayErr(msg.code);
      return;
    }
    const pcId = msg.pcId;
    if (typeof pcId !== "string" || !this.runtimes.has(pcId)) return;
    this.enqueue(pcId, () => this.onPcText(ws, pcId, msg.t, msg.code), false);
  }

  private onRelayErr(code: string | undefined) {
    if (code === "upgrade_required") {
      this.upgradeRequired = true;
    } else if (code === "frame_too_large" || code === "rate_limited" || code === "bad_version") {
      this.relayIssue = { code, at: Date.now() };
    } else {
      return;
    }
    this.emit();
  }

  private async onPcText(ws: WebSocket, pcId: string, t: string | undefined, code: string | undefined) {
    const rt = this.runtimes.get(pcId);
    if (!rt || this.ended.has(pcId)) return;

    if (t === "pc_online") {
      this.heldUntilOnline.delete(pcId);
      if (this.sessions.has(pcId)) return;
      if (rt.status !== "deviceBusy") rt.status = "connecting";
      rt.problem = null;
      rt.previewsOff = false;
      this.emit();
      const sess = await newSession(rt.pc);
      if (this.sockets.get(rt.pc.relayUrl) !== ws || this.sessions.has(pcId) || this.ended.has(pcId)) return;
      this.sessions.set(pcId, sess);
      this.sendBinary(ws, pcId, sess.handshake);
      this.armRetry(pcId);
    } else if (t === "pc_offline") {
      this.sessions.delete(pcId);
      this.rejectPending(pcId);
      if (rt.status !== "paused") rt.status = "offline";
      this.emit();
      this.armRetry(pcId);
    } else if (t === "pc_err" && code === "full") {
      this.sessions.delete(pcId);
      this.clearHandshakeTimer(pcId);
      this.rejectPending(pcId);
      rt.status = "offline";
      rt.problem = PC_FULL;
      this.emit();
    } else if (t === "pc_err" && code === "too_many") {
      this.sessions.delete(pcId);
      this.clearHandshakeTimer(pcId);
      this.rejectPending(pcId);
      rt.status = "tooMany";
      this.emit();
    } else if (t === "pc_err" && code === "plus_required") {
      this.sessions.delete(pcId);
      this.clearHandshakeTimer(pcId);
      this.rejectPending(pcId);
      rt.status = "needsPlus";
      rt.problem = null;
      this.emit();
    } else if (t === "pc_err" && (code === "paused" || code === "device_sessions")) {
      this.sessions.delete(pcId);
      this.rejectPending(pcId);
      rt.status = code === "paused" ? "paused" : "deviceBusy";
      rt.problem = null;
      if (code === "paused") this.heldUntilOnline.add(pcId);
      this.armRetry(pcId);
      this.emit();
    } else if (t === "pc_err" && code === "replaced" && this.sockets.get(rt.pc.relayUrl) === ws) {
      const now = Date.now();
      const last = this.replacedAt.get(pcId);
      this.replacedAt.set(pcId, now);
      if (last !== undefined && now - last < REPLACED_AGAIN_MS) {
        this.endSession(pcId, REPLACED);
        return;
      }
      this.sessions.delete(pcId);
      this.rejectPending(pcId);
      rt.status = "connecting";
      this.armRetry(pcId);
      this.emit();
    } else if (t === "pc_err" && code !== "replaced") {
      this.sessions.delete(pcId);
      this.rejectPending(pcId);
      rt.status = "offline";
      this.armRetry(pcId);
      this.emit();
    }
  }

  private armRetry(pcId: string) {
    this.clearHandshakeTimer(pcId);
    if (this.heldUntilOnline.has(pcId)) return;
    const tries = this.handshakeTries.get(pcId) ?? 0;
    const timer = window.setTimeout(
      () => {
        this.handshakeTimers.delete(pcId);
        const rt = this.runtimes.get(pcId);
        if (
          !rt ||
          rt.status === "online" ||
          rt.status === "tooMany" ||
          rt.status === "needsPlus" ||
          this.ended.has(pcId) ||
          document.hidden
        )
          return;
        const ws = this.sockets.get(rt.pc.relayUrl);
        if (ws?.readyState !== WebSocket.OPEN) return;
        this.handshakeTries.set(pcId, tries + 1);
        const sess = this.sessions.get(pcId);
        if (sess?.cipher) {
          this.sendBinary(ws, pcId, sess.handshake);
          this.post(pcId, { reqId: 0, op: "requestSnapshot" }).catch(() => {});
        } else {
          this.sessions.delete(pcId);
          this.restarting.add(pcId);
          this.resubscribe(rt.pc.relayUrl);
        }
        this.armRetry(pcId);
      },
      HANDSHAKE_WAIT_MS * 2 ** Math.min(tries, 3),
    );
    this.handshakeTimers.set(pcId, timer);
  }

  private resubscribe(relay: string) {
    if (this.resubscribeTimers.has(relay)) return;
    const timer = window.setTimeout(() => {
      this.resubscribeTimers.delete(relay);
      const ws = this.sockets.get(relay);
      if (ws?.readyState === WebSocket.OPEN && !document.hidden) this.sendSubscriptions(relay, ws);
    }, RESUBSCRIBE_DELAY_MS);
    this.resubscribeTimers.set(relay, timer);
  }

  private clearHandshakeTimer(pcId: string) {
    const timer = this.handshakeTimers.get(pcId);
    if (timer) window.clearTimeout(timer);
    this.handshakeTimers.delete(pcId);
  }

  private strike(pcId: string) {
    const now = Date.now();
    const s = this.strikes.get(pcId);
    const cur = s && now - s.since < STRIKE_WINDOW_MS ? s : { since: now, count: 0 };
    cur.count++;
    this.strikes.set(pcId, cur);
    if (cur.count <= MAX_STRIKES) return;
    this.strikes.delete(pcId);
    this.endSession(pcId, MISBEHAVING);
  }

  private endSession(pcId: string, problem: string) {
    const rt = this.runtimes.get(pcId);
    const ws = rt && this.sockets.get(rt.pc.relayUrl);
    this.ended.add(pcId);
    this.sessions.delete(pcId);
    this.clearHandshakeTimer(pcId);
    this.rejectPending(pcId);
    if (ws?.readyState === WebSocket.OPEN) ws.send(JSON.stringify({ t: "unsubscribe", pcId }));
    this.tabSlots.release(pcId);
    if (rt) {
      rt.status = "offline";
      rt.problem = problem;
    }
    this.emit();
  }

  private rejectPending(pcId: string) {
    const prefix = `${pcId}:`;
    this.pendingRpcs.rejectAll("PC disconnected", prefix);
    this.shots.failAll("PC disconnected", prefix);
  }

  private sendBinary(ws: WebSocket, pcId: string, payload: Uint8Array) {
    if (ws.readyState !== WebSocket.OPEN) return;
    const frame = concat(new Uint8Array([BIN_VERSION]), uuidToBytes(pcId), payload);
    ws.send(frame);
  }

  private onBinary(_ws: WebSocket, bytes: Uint8Array) {
    if (bytes.length < BIN_HEADER_LEN + 1 || bytes[0] !== BIN_VERSION) return;
    const pcId = bytesToUuid(bytes.slice(1, 17));
    if (!this.runtimes.has(pcId)) return;
    const payload = bytes.slice(BIN_HEADER_LEN);
    this.enqueue(pcId, () => this.onPcFrame(pcId, payload), true);
  }

  private async onPcFrame(pcId: string, payload: Uint8Array) {
    const sess = this.sessions.get(pcId);
    const rt = this.runtimes.get(pcId);
    if (!sess || !rt) return;

    if (payload[0] === FRAME_HANDSHAKE && sess.cipher) {
      await this.rekey(pcId, sess, payload);
      return;
    }

    if (payload[0] === FRAME_HANDSHAKE) {
      try {
        const pcStaticPub = fromB64Url(sess.pc.pcPubB64);
        const pcEphemPub = await verifyHandshake(pcStaticPub, payload, DIR_PC_TO_VIEWER, pcId, sess.pc.deviceId);
        sess.cipher = await SessionCipher.derive(sess.ephemPriv, pcEphemPub, pcEphemPub, sess.ephemPubRaw, false);
        sess.lastRx = Date.now();
      } catch (err) {
        console.error("E2EE handshake verification failed for PC", pcId, err);
        this.endSession(pcId, BAD_HANDSHAKE);
        return;
      }
      this.post(pcId, { reqId: 0, op: "ping" }).catch(() => {});
      return;
    }

    if (payload[0] === FRAME_DATA && sess.cipher) {
      let pt: Uint8Array;
      try {
        pt = await sess.cipher.open(payload);
      } catch {
        this.strike(pcId);
        return;
      }
      sess.lastRx = Date.now();
      if (pt.length < 2) {
        this.strike(pcId);
        return;
      }
      const kind = pt[0];
      if (kind === APP_KIND_JSON) {
        let raw: unknown = null;
        try {
          raw = JSON.parse(dec.decode(pt.slice(1)));
        } catch {
          raw = null;
        }
        const ev = parseEvent(raw);
        if (ev) this.handleEvent(rt, ev);
        else if (isUnknownEvent(raw)) console.debug("remote: ignored an event type this dashboard doesn't know", pcId);
        else {
          console.warn("remote: dropped a malformed event from PC", pcId);
          const now = Date.now();
          if (now - sess.badEvents.since >= BAD_EVENT_WINDOW_MS) sess.badEvents = { since: now, count: 0 };
          if (++sess.badEvents.count >= MAX_BAD_EVENTS) return this.endSession(pcId, BAD_DATA);
          rt.problem = BAD_DATA;
          this.strike(pcId);
          this.emit();
        }
      } else if (kind === APP_KIND_PREVIEW) {
        this.previews.receive(rt, pt);
      } else if (kind === APP_KIND_SHOT && pt.length > SHOT_HEADER_LEN) {
        this.shots.accept(pcId, pt);
      } else {
        this.strike(pcId);
      }
    } else {
      this.strike(pcId);
    }
  }

  private async rekey(pcId: string, sess: SessionState, payload: Uint8Array) {
    let pcEphemPub: Uint8Array;
    try {
      pcEphemPub = await verifyHandshake(
        fromB64Url(sess.pc.pcPubB64),
        payload,
        DIR_PC_TO_VIEWER,
        pcId,
        sess.pc.deviceId,
      );
    } catch {
      this.strike(pcId);
      return;
    }
    this.strike(pcId);
    const rt = this.runtimes.get(pcId);
    const ws = this.sockets.get(sess.pc.relayUrl);
    if (!rt || !ws || this.sessions.get(pcId) !== sess) return;
    const next = await newSession(sess.pc);
    next.cipher = await SessionCipher.derive(next.ephemPriv, pcEphemPub, pcEphemPub, next.ephemPubRaw, false);
    if (this.sessions.get(pcId) !== sess) return;
    this.sessions.set(pcId, next);
    this.rejectPending(pcId);
    rt.status = "connecting";
    this.emit();
    this.sendBinary(ws, pcId, next.handshake);
    this.post(pcId, { reqId: 0, op: "ping" }).catch(() => {});
    this.armRetry(pcId);
  }

  private retryNeedingPlus(relay: string) {
    const waiting = [...this.runtimes.values()].filter((rt) => rt.status === "needsPlus" && rt.pc.relayUrl === relay);
    if (waiting.length === 0) return;
    for (const rt of waiting) rt.status = "connecting";
    this.resubscribe(relay);
  }

  private handleEvent(rt: PcRuntime, ev: RemoteEvent) {
    const wasFree = isFree(rt);
    switch (ev.t) {
      case "snapshot":
        rt.snapshot = { ...ev.data, pcName: [...cleanName(ev.data.pcName)].slice(0, MAX_PC_NAME).join("") };
        this.setBatch(rt, ev.batch, ALL_LISTS);
        if (isFree(rt)) this.watched = rt.pc.pcId;
        rt.status = "online";
        rt.problem = null;
        rt.lastNotice = null;
        this.snapshotRequests.cancel(rt.pc.pcId);
        this.clearHandshakeTimer(rt.pc.pcId);
        this.handshakeTries.delete(rt.pc.pcId);
        break;
      case "accountsUpdated":
        if (rt.snapshot) {
          rt.snapshot = { ...rt.snapshot, accounts: ev.accounts, groups: ev.groups };
          this.setBatch(rt, ev.batch, ["accounts", "groups"]);
        }
        break;
      case "accountsPage": {
        if (!rt.snapshot) return;
        const accounts =
          this.ofBatch(rt, "accounts", ev.batch) && appendPage(rt, rt.snapshot.accounts, ev.offset, ev.accounts);
        if (!accounts) return this.resync(rt);
        rt.snapshot = { ...rt.snapshot, accounts };
        break;
      }
      case "page": {
        if (!rt.snapshot) return;
        const next = this.ofBatch(rt, ev.page.list, ev.batch) && withPage(rt, rt.snapshot, ev.offset, ev.page);
        if (!next) return this.resync(rt);
        rt.snapshot = next;
        break;
      }
      case "instancesUpdated":
        if (rt.snapshot) {
          rt.snapshot = { ...rt.snapshot, instances: ev.instances };
          this.setBatch(rt, ev.batch, ["instances"]);
        }
        break;
      case "metricsUpdated":
        if (rt.snapshot) {
          this.setBatch(rt, ev.batch, ["metrics"]);
          rt.snapshot = {
            ...rt.snapshot,
            metrics: ev.metrics,
            systemUsage: ev.systemUsage,
            windowsLocked: ev.windowsLocked,
            vaultLocked: ev.vaultLocked,
            shutdownAt: ev.shutdownAt,
            tuner: ev.tuner,
            plus: ev.plus,
          };
        }
        break;
      case "bulkProgress":
        if (rt.snapshot) {
          rt.snapshot = { ...rt.snapshot, bulkProgress: ev.progress };
          this.setBatch(rt, ev.batch, ["bulkItems"]);
        }
        break;
      case "notice":
        rt.lastNotice = { error: ev.error, message: ev.message, at: Date.now() };
        if (ev.error && !rt.snapshot) rt.problem = ev.message;
        break;
      case "rpcResult":
        this.pendingRpcs.settle(`${rt.pc.pcId}:${ev.reqId}`, ev);
        return;
      case "webRtcSignal":
        return;
    }
    if (wasFree && !isFree(rt)) this.retryNeedingPlus(rt.pc.relayUrl);
    this.emit();
  }

  private setBatch(rt: PcRuntime, batch: number, lists: ListName[]) {
    const batches = this.listBatches.get(rt.pc.pcId) ?? {};
    for (const list of lists) batches[list] = batch;
    this.listBatches.set(rt.pc.pcId, batches);
  }

  private ofBatch(rt: PcRuntime, list: ListName, batch: number): boolean {
    return this.listBatches.get(rt.pc.pcId)?.[list] === batch;
  }

  private resync(rt: PcRuntime) {
    rt.lastNotice = { error: true, message: LIST_GAP, at: Date.now() };
    this.emit();
    this.snapshotRequests.schedule(rt.pc.pcId);
  }

  watchPreview(pcId: string, instanceId: string, draw: (jpeg: Blob) => Promise<void>): () => void {
    return this.previews.watch(pcId, instanceId, draw);
  }

  setPreviewTargets(pcId: string, targets: RemotePreviewTarget[]) {
    this.previews.setTargets(pcId, targets);
  }

  async screenshot(pcId: string, instanceId: string): Promise<Blob> {
    const reqId = this.pendingRpcs.freeReqId(pcId);
    return this.shots.receive(`${pcId}:${reqId}`, () =>
      this.rpc(pcId, { op: "screenshot", id: instanceId }, SHOT_MS, reqId),
    );
  }

  async rpc<T = unknown>(
    pcId: string,
    cmd: Record<string, unknown>,
    timeoutMs = 15_000,
    reqId = this.pendingRpcs.freeReqId(pcId),
  ): Promise<T> {
    this.channel(pcId);
    const key = `${pcId}:${reqId}`;
    const result = this.pendingRpcs.wait<T>(key, timeoutMs);
    try {
      await this.post(pcId, { reqId, ...cmd });
    } catch (err) {
      this.pendingRpcs.drop(key);
      throw err;
    }
    return result;
  }

  private channel(pcId: string): { ws: WebSocket; cipher: SessionCipher } {
    const sess = this.sessions.get(pcId);
    const cipher = sess?.cipher;
    if (!sess || !cipher) throw new Error("PC is not connected");
    const ws = this.sockets.get(sess.pc.relayUrl);
    if (!ws || ws.readyState !== WebSocket.OPEN) throw new Error("Relay offline");
    return { ws, cipher };
  }

  private async post(pcId: string, body: Record<string, unknown>): Promise<void> {
    const { ws, cipher } = this.channel(pcId);
    const payload = concat(new Uint8Array([APP_KIND_JSON]), enc.encode(JSON.stringify(body)));
    const sent = (this.outbound.get(pcId) ?? Promise.resolve()).then(async () =>
      this.sendBinary(ws, pcId, await cipher.seal(payload)),
    );
    this.outbound.set(
      pcId,
      sent.catch(() => {}),
    );
    await sent;
  }
}
