import { describe, expect, it, vi } from "vitest";
import { concat, FRAME_HANDSHAKE } from "../crypto";
import { enc, onlinePc, PC_ID, settle, stubBrowser, tick, until } from "./fakePc";

function previewFrame(instanceId: string): Uint8Array {
  const id = enc.encode(instanceId);
  return concat(new Uint8Array([2, id.length]), id, new Uint8Array(9));
}

function pictureFrame(instanceId: string, seq: number): Uint8Array {
  const id = enc.encode(instanceId);
  const meta = new Uint8Array(9);
  new DataView(meta.buffer).setUint32(0, seq, true);
  meta[8] = 1;
  return concat(new Uint8Array([2, id.length]), id, meta, new Uint8Array([0xff]));
}

describe("RemoteManager", () => {
  stubBrowser();

  it("strikes previews nobody asked for, but not ones still in flight after a change", async () => {
    const { mgr, ws, rt, send, sendRaw, cipher } = await onlinePc();
    mgr.setPreviewTargets(PC_ID, [{ instanceId: "a", maxW: 320, fps: 15 }]);
    await settle();
    const read = ws.payloads().length;
    mgr.setPreviewTargets(PC_ID, []);
    await until(() => ws.payloads().length > read);
    const req = JSON.parse(new TextDecoder().decode((await cipher.open(ws.payloads()[read])).slice(1)));
    await send({ t: "rpcResult", reqId: req.reqId, ok: true, data: { subscribed: 0 } });
    await settle();
    for (let i = 0; i < 60; i++) await sendRaw(previewFrame("a"));
    await settle();
    expect(rt().status).toBe("online");
    for (let i = 0; i < 51; i++) await sendRaw(previewFrame("ghost"));
    await until(() => rt().status === "offline");
    expect(rt().problem).toMatch(/did not ask for/);
    mgr.destroy();
  });

  it("acks pictures at once until the PC's ack budget runs out, then only the newest", async () => {
    const { mgr, ws, sendRaw, cipher } = await onlinePc();
    mgr.setPreviewTargets(PC_ID, [{ instanceId: "a", maxW: 320, fps: 30 }]);
    let read = ws.payloads().length;
    const acks: number[] = [];
    const ackedUpTo = async (n: number) => {
      for (let i = 0; i < 500 && acks.length < n; i++) {
        for (const p of ws.payloads().slice(read)) {
          read++;
          const msg = JSON.parse(new TextDecoder().decode((await cipher.open(p)).slice(1)));
          if (msg.op === "previewAck") acks.push(msg.seq);
        }
        if (acks.length < n) await tick();
      }
    };
    for (let seq = 1; seq <= 100; seq++) {
      await sendRaw(pictureFrame("a", seq));
      if (seq <= 90) await ackedUpTo(seq);
    }
    await settle();
    await ackedUpTo(90);
    expect(acks).toHaveLength(90);
    vi.advanceTimersByTime(20);
    await ackedUpTo(91);
    expect(acks).toEqual([...Array.from({ length: 90 }, (_, i) => i + 1), 100]);
    mgr.destroy();
  });

  it("does not strike previews of targets the PC refused to change", async () => {
    const { mgr, ws, rt, send, sendRaw, cipher } = await onlinePc();
    mgr.setPreviewTargets(PC_ID, [{ instanceId: "a", maxW: 320, fps: 15 }]);
    await settle();
    const read = ws.payloads().length;
    mgr.setPreviewTargets(PC_ID, []);
    await until(() => ws.payloads().length > read);
    const req = JSON.parse(new TextDecoder().decode((await cipher.open(ws.payloads()[read])).slice(1)));
    expect(req.op).toBe("subscribePreviews");
    await send({ t: "rpcResult", reqId: req.reqId, ok: false, error: "slow down", code: "rate_limited" });
    vi.advanceTimersByTime(5_000);
    for (let i = 0; i < 120; i++) await sendRaw(previewFrame("a"));
    await settle();
    expect(rt().status).toBe("online");
    mgr.destroy();
  });

  it("strikes the old targets' previews once every retry of a change was refused", async () => {
    const { mgr, ws, rt, send, sendRaw, cipher } = await onlinePc();
    const read = { i: 0 };
    const nextRequest = async (op: string) => {
      for (let tries = 0; tries < 500; tries++) {
        while (read.i < ws.payloads().length) {
          const p = ws.payloads()[read.i++];
          if (p[0] === FRAME_HANDSHAKE) continue;
          const msg = JSON.parse(new TextDecoder().decode((await cipher.open(p)).slice(1)));
          if (msg.op === op) return msg;
        }
        await tick();
      }
      throw new Error(`no ${op} request`);
    };
    mgr.setPreviewTargets(PC_ID, [{ instanceId: "a", maxW: 320, fps: 15 }]);
    await send({
      t: "rpcResult",
      reqId: (await nextRequest("subscribePreviews")).reqId,
      ok: true,
      data: { subscribed: 1 },
    });
    mgr.setPreviewTargets(PC_ID, []);
    for (let attempt = 0; attempt < 5; attempt++) {
      await send({
        t: "rpcResult",
        reqId: (await nextRequest("subscribePreviews")).reqId,
        ok: false,
        error: "slow down",
        code: "rate_limited",
      });
      await settle();
      if (attempt < 4) vi.advanceTimersByTime(1_000 * 2 ** attempt);
    }
    for (let i = 0; i < 150; i++) {
      await sendRaw(previewFrame("a"));
      vi.advanceTimersByTime(100);
    }
    await until(() => rt().status === "offline");
    expect(rt().problem).toMatch(/did not ask for/);
    mgr.destroy();
  });

  it("strikes the old targets' previews once a PC that never confirms has had every retry, however often it is asked again", async () => {
    const { mgr, rt, send, sendRaw } = await onlinePc();
    mgr.setPreviewTargets(PC_ID, [{ instanceId: "a", maxW: 320, fps: 15 }]);
    for (let round = 0; round < 20; round++) {
      mgr.setPreviewTargets(PC_ID, round % 2 ? [] : [{ instanceId: "b", maxW: 320, fps: 15 }]);
      await send({ t: "rpcResult", reqId: 1, ok: true });
      vi.advanceTimersByTime(3_000);
      await tick();
    }
    await settle();
    expect(rt().status).toBe("online");
    for (let i = 0; i < 60; i++) await sendRaw(previewFrame("a"));
    await until(() => rt().status === "offline");
    expect(rt().problem).toMatch(/did not ask for/);
    mgr.destroy();
  });
});
