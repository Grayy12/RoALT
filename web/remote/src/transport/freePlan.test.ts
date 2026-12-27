import { describe, expect, it, vi } from "vitest";
import { isFree } from "../transport";
import { onlinePc, PC_ID, settle, snapshot, stubBrowser, until, type FakeWs } from "./fakePc";

describe("RemoteManager", () => {
  stubBrowser();

  describe("on the free plan", () => {
    const OTHER_PC = "99999999-2222-4333-8444-555555555555";
    const lastSubscribed = (ws: FakeWs) => {
      const subs = ws.texts().filter((m) => m.t === "subscribe");
      return (subs[subs.length - 1].pcs as { pcId: string }[]).map((p) => p.pcId);
    };
    const withOtherPc = async () => {
      const online = await onlinePc();
      await online.send({ t: "snapshot", batch: 2, data: { ...snapshot, plus: { tier: "free", until: null } } });
      await until(() => online.rt().snapshot?.plus?.tier === "free");
      const pc = online.rt().pc;
      online.mgr.setPcs([{ ...pc, pcId: OTHER_PC, pcName: "Laptop" }, pc]);
      online.ws.text({ t: "pc_err", pcId: OTHER_PC, code: "plus_required" });
      const other = () => online.mgr.getRuntimes()[OTHER_PC];
      await until(() => other().status === "needsPlus");
      return { ...online, other };
    };

    it("lists the PC it watches first, so the relay keeps that one", async () => {
      const { mgr, ws, rt } = await withOtherPc();
      expect(lastSubscribed(ws)).toEqual([PC_ID, OTHER_PC]);
      expect(rt().status).toBe("online");
      mgr.destroy();
    });

    it("waits for a choice instead of retrying a PC that needs Plus", async () => {
      const { mgr, ws, other } = await withOtherPc();
      const sent = ws.texts().filter((m) => m.t === "subscribe").length;
      ws.text({ t: "pc_err", pcId: OTHER_PC, code: "plus_required" });
      await settle();
      vi.advanceTimersByTime(11_000);
      expect(other().status).toBe("needsPlus");
      expect(ws.texts().filter((m) => m.t === "subscribe")).toHaveLength(sent);
      mgr.destroy();
    });

    it("switches to the PC picked with Watch this PC", async () => {
      const { mgr, ws, rt, other } = await withOtherPc();
      mgr.watch(OTHER_PC);
      expect(lastSubscribed(ws)).toEqual([OTHER_PC, PC_ID]);
      expect(other().status).toBe("connecting");
      ws.text({ t: "pc_online", pcId: OTHER_PC });
      ws.text({ t: "pc_err", pcId: PC_ID, code: "plus_required" });
      await until(() => rt().status === "needsPlus");
      expect(other().status).toBe("connecting");
      mgr.destroy();
    });

    it("connects a waiting PC as soon as it gets Plus", async () => {
      const { mgr, ws, other } = await withOtherPc();
      ws.text({ t: "pc_online", pcId: OTHER_PC });
      await until(() => other().status === "connecting");
      mgr.destroy();
    });

    it("asks again for a waiting PC once the watched one no longer takes the free place", async () => {
      const { mgr, ws, send, other } = await withOtherPc();
      const sent = ws.texts().filter((m) => m.t === "subscribe").length;
      await send({ t: "snapshot", batch: 3, data: { ...snapshot, plus: { tier: "plus", until: 5 } } });
      await until(() => other().status === "connecting");
      vi.advanceTimersByTime(1_000);
      expect(ws.texts().filter((m) => m.t === "subscribe")).toHaveLength(sent + 1);
      mgr.destroy();
    });

    it("follows a plan that changes mid-session", async () => {
      const { mgr, rt, send } = await onlinePc();
      const metrics = {
        t: "metricsUpdated",
        batch: 2,
        metrics: [],
        systemUsage: null,
        windowsLocked: false,
        vaultLocked: false,
        shutdownAt: null,
        tuner: null,
      };
      expect(isFree(rt())).toBe(false);
      await send({ ...metrics, plus: { tier: "free", until: null } });
      await until(() => isFree(rt()));
      await send({ ...metrics, batch: 3, plus: { tier: "plus", until: 5 } });
      await until(() => !isFree(rt()));
      mgr.destroy();
    });
  });
});
