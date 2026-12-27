import { describe, expect, it } from "vitest";
import { concat } from "../crypto";
import { onlinePc, PC_ID, settle, stubBrowser, until } from "./fakePc";

describe("RemoteManager", () => {
  stubBrowser();

  describe("a screenshot", () => {
    const part = (reqId: number, n: number, of: number, bytes: number[]) => {
      const head = new Uint8Array(9);
      const dv = new DataView(head.buffer);
      head[0] = 4;
      dv.setUint32(1, reqId, true);
      dv.setUint16(5, n, true);
      dv.setUint16(7, of, true);
      return concat(head, new Uint8Array(bytes));
    };
    const asked = async () => {
      const pc = await onlinePc();
      const from = pc.ws.payloads().length;
      const picture = pc.mgr.screenshot(PC_ID, "i1");
      picture.catch(() => {});
      await until(() => pc.ws.payloads().length > from);
      const frames = pc.ws.payloads();
      for (const p of frames.slice(1, from)) await pc.cipher.open(p);
      const { op, id, reqId } = JSON.parse(new TextDecoder().decode((await pc.cipher.open(frames[from])).slice(1)));
      expect([op, id]).toEqual(["screenshot", "i1"]);
      const answer = (data: unknown) => pc.send({ t: "rpcResult", reqId, ok: true, data, error: null, code: null });
      return { ...pc, picture, reqId, answer };
    };

    it("is put together from its parts", async () => {
      const { picture, reqId, answer, sendRaw } = await asked();
      await answer({ screenshot: { width: 2, height: 1, bytes: 5, parts: 2 } });
      await sendRaw(part(reqId, 0, 2, [1, 2, 3]));
      await sendRaw(part(reqId + 1, 1, 2, [9]));
      await sendRaw(part(reqId, 1, 2, [4, 5]));
      expect([...new Uint8Array(await (await picture).arrayBuffer())]).toEqual([1, 2, 3, 4, 5]);
    });

    it("that lost bytes is refused", async () => {
      const { picture, reqId, answer, sendRaw } = await asked();
      await answer({ screenshot: { width: 2, height: 1, bytes: 5, parts: 1 } });
      await sendRaw(part(reqId, 0, 1, [1, 2, 3]));
      await expect(picture).rejects.toThrow("didn't arrive whole");
    });

    it("ends with the connection", async () => {
      const { picture, answer, ws } = await asked();
      await answer({ screenshot: { width: 2, height: 1, bytes: 5, parts: 2 } });
      await settle();
      ws.text({ t: "pc_offline", pcId: PC_ID });
      await expect(picture).rejects.toThrow("PC disconnected");
    });
  });
});
