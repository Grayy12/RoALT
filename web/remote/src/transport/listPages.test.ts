import { describe, expect, it, vi } from "vitest";
import { onlinePc, opsSince, settle, snapshot, stubBrowser, until } from "./fakePc";

describe("RemoteManager", () => {
  stubBrowser();

  it("appends list pages only where they continue the list, and reloads a list that lost a page", async () => {
    const { mgr, ws, rt, send, cipher } = await onlinePc();
    const read = ws.payloads().length;
    await send({ t: "page", batch: 1, offset: 1, page: { list: "groups", items: [{ id: 2, name: "Main" }] } });
    await send({ t: "page", batch: 1, offset: 5, page: { list: "groups", items: [{ id: 3, name: "Stale" }] } });
    await until(() => rt().snapshot?.groups.length === 2);
    await settle();
    expect(rt().snapshot?.groups.map((g) => g.id)).toEqual([1, 2]);
    expect(rt().lastNotice?.message).toMatch(/got lost/);
    const ops: unknown[] = [];
    for (const p of ws.payloads().slice(read))
      ops.push(JSON.parse(new TextDecoder().decode((await cipher.open(p)).slice(1))).op);
    expect(ops).toContain("requestSnapshot");
    mgr.destroy();
  });

  it("reloads a list instead of mixing in pages of an update whose first page was lost", async () => {
    const { mgr, ws, rt, send, cipher } = await onlinePc();
    const read = ws.payloads().length;
    await send({ t: "page", batch: 1, offset: 0, page: { list: "groups", items: [{ id: 9, name: "New" }] } });
    await until(() => rt().lastNotice !== null);
    await settle();
    expect(rt().snapshot?.groups.map((g) => g.id)).toEqual([1]);
    expect(await opsSince(ws, cipher, read)).toContain("requestSnapshot");
    mgr.destroy();
  });

  it("reloads a list instead of adding a page of another update that happens to continue it", async () => {
    const { mgr, ws, rt, send, cipher } = await onlinePc();
    const read = ws.payloads().length;
    await send({
      t: "page",
      batch: 2,
      offset: 1,
      page: { list: "groups", items: [{ id: 11, name: "Second of a lost update" }] },
    });
    await until(() => rt().lastNotice !== null);
    await settle();
    expect(rt().snapshot?.groups.map((g) => g.id)).toEqual([1]);
    expect(await opsSince(ws, cipher, read)).toContain("requestSnapshot");
    await send({ t: "accountsUpdated", batch: 3, accounts: [], groups: [{ id: 5, name: "New" }] });
    await send({ t: "page", batch: 3, offset: 1, page: { list: "groups", items: [{ id: 6, name: "Next" }] } });
    await until(() => rt().snapshot?.groups.length === 2);
    expect(rt().snapshot?.groups.map((g) => g.id)).toEqual([5, 6]);
    mgr.destroy();
  });

  it("asks for the snapshot again once the backoff ends when a list loses a page during it", async () => {
    const { mgr, ws, rt, send, cipher } = await onlinePc();
    const gap = () =>
      send({ t: "page", batch: 1, offset: 5, page: { list: "groups", items: [{ id: 3, name: "Lost" }] } });
    const seen = { read: ws.payloads().length, requests: 0 };
    const requests = async () => {
      const from = seen.read;
      seen.read = ws.payloads().length;
      const ops = await opsSince(ws, cipher, from);
      seen.requests += ops.filter((op) => op === "requestSnapshot").length;
      return seen.requests;
    };
    await gap();
    await until(() => rt().lastNotice !== null);
    await settle();
    expect(await requests()).toBe(1);
    await send({ t: "snapshot", batch: 1, data: snapshot });
    await until(() => rt().lastNotice === null);
    await gap();
    await until(() => rt().lastNotice !== null);
    await settle();
    expect(await requests()).toBe(1);
    vi.advanceTimersByTime(2_000);
    await settle();
    expect(await requests()).toBe(2);
    mgr.destroy();
  });

  it("stops at 10,000 items with a notice instead of reloading the list forever", async () => {
    const { mgr, ws, rt, send, cipher } = await onlinePc();
    const read = ws.payloads().length;
    const items = (from: number, n: number) => Array.from({ length: n }, (_, i) => ({ id: from + i, name: "g" }));
    await send({ t: "page", batch: 1, offset: 1, page: { list: "groups", items: items(2, 9_999) } });
    await send({ t: "page", batch: 1, offset: 10_000, page: { list: "groups", items: items(10_001, 5) } });
    await until(() => rt().lastNotice !== null);
    await settle();
    expect(rt().snapshot?.groups).toHaveLength(10_000);
    expect(rt().lastNotice).toMatchObject({ error: true, message: expect.stringMatching(/10,000/) });
    const ops: unknown[] = [];
    for (const p of ws.payloads().slice(read))
      ops.push(JSON.parse(new TextDecoder().decode((await cipher.open(p)).slice(1))).op);
    expect(ops).not.toContain("requestSnapshot");
    mgr.destroy();
  });
});
