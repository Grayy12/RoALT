import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import { SettingsForm } from "./components/AccountSettings";
import { ClientsView } from "./components/ClientsView";
import { CrashBody } from "./components/CrashSheet";
import { FleetView } from "./components/FleetView";
import { HistoryView } from "./components/HistoryView";
import { LaunchView } from "./components/LaunchView";
import { MonitorView } from "./components/MonitorView";
import { NOW, PlannedList, secondsUntil } from "./components/Planned";
import { PlaytimeChart } from "./components/PlaytimeChart";
import { pictureName } from "./components/Screenshot";
import { fleetOf, onEachPc } from "./fleet";
import { activityDetail, fmtDuration, fmtPcDay, fmtWhen } from "./format";
import type { PairedPc } from "./storage";
import type { PcRuntime, RemoteManager } from "./transport";
import type { PcConnStatus, RemoteAccountSettings, RemoteCrashDetail, RemoteInstance, RemoteSnapshot } from "./types";
import { parseAccountSettings, parseCrash, parseHistory, parsePlaytime, parseSchedules } from "./validate";

const manager = {} as RemoteManager;
const noop = () => {};
vi.stubGlobal("document", { visibilityState: "visible" });

const instance = (id: string, accountId: number, more: Partial<RemoteInstance> = {}): RemoteInstance => ({
  id,
  accountId,
  state: "inGame",
  atHome: false,
  target: { kind: "place", placeId: 5 },
  placeId: 5,
  startedAt: 0,
  endedAt: null,
  note: null,
  limits: { cpuCap: null, eco: false, trimEveryMin: null, affinity: null },
  antiAfk: false,
  fpsCap: null,
  relaunching: false,
  fallen: false,
  next: [],
  ...more,
});

const snapshot: RemoteSnapshot = {
  pcName: "PC",
  appVersion: "1.9.0",
  role: "control",
  vaultLocked: false,
  windowsLocked: false,
  accounts: [{ id: 1, username: "alt_one", displayName: "Alt", alias: "", main: false, status: "valid", groupIds: [] }],
  groups: [],
  favourites: [],
  instances: [instance("a", 1)],
  metrics: [],
  systemUsage: { cpuPct: 12, memUsedMb: 2048, memTotalMb: 16384 },
  bulkProgress: null,
  shutdownAt: null,
  crashes: [{ id: 1, accountId: 1, kind: "crash", at: 0, reason: null }],
  tuner: null,
  plus: { tier: "plus", until: null },
  limited: false,
  features: ["history", "crash", "accountSettings", "rejoinCrashed"],
};

const pc = (n: number): PairedPc =>
  ({ pcId: `pc${n}`, pcName: `PC ${n}`, deviceId: "d", relayUrl: "wss://r" }) as unknown as PairedPc;
const runtime = (p: PairedPc, more: Partial<RemoteSnapshot> = {}, status: PcConnStatus = "online"): PcRuntime => ({
  pc: p,
  status,
  snapshot: { ...snapshot, ...more },
  previews: {},
  lastNotice: null,
  problem: null,
  previewsOff: false,
});
const older = (rt: PcRuntime): PcRuntime => {
  const { features: _, limited: __, ...rest } = rt.snapshot!;
  return { ...rt, snapshot: rest as RemoteSnapshot };
};

describe("a limited device", () => {
  const clients = (rt: PcRuntime) => renderToStaticMarkup(<ClientsView rt={rt} manager={manager} onToast={noop} />);
  const monitor = (rt: PcRuntime) => renderToStaticMarkup(<MonitorView rt={rt} manager={manager} onToast={noop} />);

  it("gets no controls for the whole PC", () => {
    const [all, limited] = [runtime(pc(1)), runtime(pc(1), { limited: true })];
    for (const control of ["Minimize all", "Restore all", "Tile grid", "Close all"]) {
      expect(clients(all)).toContain(control);
      expect(clients(limited)).not.toContain(control);
    }
    expect(clients(limited)).toContain("Rejoin");
    expect(monitor(all)).toContain("Panic Kill");
    expect(monitor(limited)).not.toMatch(/Panic Kill|Shutdown/);
    expect(clients(older(all))).toContain("Close all");
  });
});

describe("features", () => {
  const launch = (rt: PcRuntime) => renderToStaticMarkup(<LaunchView rt={rt} manager={manager} onToast={noop} />);

  it("stay hidden for a PC that doesn't know them", () => {
    expect(launch(runtime(pc(1)))).toContain("Settings of Alt");
    expect(launch(older(runtime(pc(1))))).not.toContain("Settings of Alt");
  });

  it("carry a Plus tag on the free plan", () => {
    const free = runtime(pc(1), { plus: { tier: "free", until: null } });
    expect(launch(free)).toContain(">Plus<");
    expect(renderToStaticMarkup(<HistoryView rt={free} manager={manager} />)).toContain("needs Remote Plus");
    expect(launch(runtime(pc(1)))).not.toContain(">Plus<");
  });
});

describe("planned launches", () => {
  const launch = {
    id: 7,
    at: 1_800_000_000_000,
    state: "waiting",
    note: null,
    favourite: "Farm",
    accounts: [1, 2],
    placeId: null,
    device: "Phone",
  } as const;
  const list = (planned: unknown, snap = snapshot) =>
    renderToStaticMarkup(<PlannedList planned={parseSchedules({ schedules: planned })} snap={snap} onCancel={noop} />);

  it("are sent as seconds from now, whatever the phone's clock says", () => {
    const wrong = new Date(2031, 2, 30, 1, 0).getTime();
    expect(secondsUntil({ choice: "120", at: "" }, wrong)).toBe(7200);
    expect(secondsUntil({ choice: "at", at: "2031-03-30T01:45" }, wrong)).toBe(2700);
    const winter = new Date("2031-01-10T12:00").getTime();
    expect(secondsUntil({ choice: "at", at: "2031-01-10T12:00" }, winter)).toBeNull();
    expect(secondsUntil({ choice: "at", at: "2031-01-18T12:00" }, winter)).toBeNull();
    expect(secondsUntil({ choice: "at", at: "" }, winter)).toBeNull();
    expect(secondsUntil(NOW, winter)).toBeNull();
  });

  it("show the PC's times, why one was missed, and a way out only with control", () => {
    const html = list({
      launches: [
        launch,
        { ...launch, id: 8, state: "missed", note: "RoALT was locked." },
        { ...launch, id: 9, state: "done", favourite: "Gone" },
      ],
      closeAt: launch.at,
    });
    expect(html).toContain("★ Farm · 2 accounts");
    expect(html).toContain(fmtWhen(launch.at));
    expect(html).toContain("RoALT was locked.");
    expect(html).toContain("Close every client");
    expect(html).toContain("Dismiss");
    expect(html).not.toContain("Gone");
    expect(list({ launches: [launch], closeAt: null }, { ...snapshot, role: "readonly" })).not.toContain("<button");
    expect(list({ launches: [], closeAt: null })).toBe("");
    expect(() => parseSchedules({ schedules: { launches: [{ ...launch, at: "soon" }], closeAt: null } })).toThrow();
  });
});

describe("the fleet", () => {
  it("counts what each PC would do and leaves out those that can't", () => {
    const fell = instance("b", 1, { state: "exited", endedAt: 5, fallen: true, note: "Roblox crashed" });
    const pcs = [1, 2, 3, 4, 5, 6, 7].map(pc);
    const fleet = fleetOf(pcs, {
      pc1: runtime(pcs[0], { instances: [instance("a", 1), fell] }),
      pc2: runtime(pcs[1], { plus: { tier: "free", until: null }, instances: [instance("a", 1), fell] }),
      pc3: runtime(pcs[2], { role: "readonly", instances: [fell] }),
      pc4: runtime(pcs[3], { limited: true, instances: [instance("a", 1), fell] }),
      pc5: runtime(pcs[4], {}, "offline"),
      pc6: { ...runtime(pcs[5], {}, "needsPlus"), snapshot: null },
      pc7: runtime(pcs[6], { vaultLocked: true, instances: [fell] }),
    });
    expect(fleet.rows.map((r) => r.state)).toEqual(["online", "free", "online", "online", "offline", "free", "online"]);
    expect(fleet.rejoin.map((t) => [t.pcId, t.count])).toEqual([
      ["pc1", 1],
      ["pc4", 1],
      ["pc7", 1],
    ]);
    expect(fleet.close.map((t) => [t.pcId, t.count])).toEqual([["pc1", 1]]);
    expect(fleet.rows[0]).toMatchObject({ inGame: 1, notInGame: 0, cpuPct: 12, tier: "plus" });
    expect(fleet.rows[4]).toMatchObject({ inGame: 0, cpuPct: null });
    const texts = fleet.problems
      .filter((p) => p.pcId === "pc1" || p.pcId === "pc5" || p.pcId === "pc7")
      .map((p) => p.text);
    expect(texts).toEqual([
      "Alt: Roblox crashed",
      "Offline",
      "The vault is locked: nothing can launch or rejoin",
      "Alt: Roblox crashed",
    ]);
  });

  it("takes an older PC's disconnected clients as trouble but never asks it to rejoin", () => {
    const { fallen: _, ...old } = instance("a", 1, { state: "disconnected" });
    const atHome = fleetOf([pc(1)], { pc1: runtime(pc(1), { instances: [instance("h", 1, { atHome: true })] }) });
    expect(atHome.rows[0]).toMatchObject({ inGame: 0, notInGame: 1 });
    const fleet = fleetOf([pc(1)], { pc1: older(runtime(pc(1), { instances: [old as RemoteInstance] })) });
    expect([fleet.problems.length, fleet.rejoin.length]).toEqual([1, 0]);
  });

  it("shows 50 problems of a huge fleet first, and nothing to do when all is well", () => {
    const pcs = Array.from({ length: 16 }, (_, n) => pc(n));
    const down = Array.from({ length: 100 }, (_, n) => instance(`i${n}`, n, { state: "exited", fallen: true }));
    const view = (instances: RemoteInstance[]) =>
      renderToStaticMarkup(
        <FleetView
          fleet={fleetOf(pcs, Object.fromEntries(pcs.map((p) => [p.pcId, runtime(p, { instances })])))}
          manager={manager}
          onOpen={noop}
          onToast={noop}
        />,
      );
    expect(view(down).match(/: crashed</g)).toHaveLength(50);
    expect(view(down)).toContain("Show more");
    expect(view(down)).toContain("Rejoin everything that crashed (1600)");
    expect(view([])).toMatch(/Nothing to rejoin.*Nothing to close.*Everything looks fine/s);
  });

  it("carries on when one PC fails and names it", async () => {
    const targets = [1, 2, 3].map((n) => ({ pcId: `pc${n}`, name: `PC ${n}`, count: 1 }));
    const asked: string[] = [];
    const results = await onEachPc(targets, async (id) => {
      asked.push(id);
      if (id === "pc2") throw new Error("Unlock RoALT on the PC first.");
    });
    expect(asked).toEqual(["pc1", "pc2", "pc3"]);
    expect(results.filter((r) => r.error)).toEqual([{ name: "PC 2", error: "Unlock RoALT on the PC first." }]);
  });
});

describe("history", () => {
  it("keeps the PC's days whatever this device's timezone is", () => {
    expect(fmtPcDay(20261222, { day: "numeric" })).toBe("22");
    expect(fmtPcDay(20260101, { year: "numeric", month: "numeric", day: "numeric" })).toMatch(/2026/);
    const chart = renderToStaticMarkup(
      <PlaytimeChart
        days={[
          { day: 20261221, ms: 0 },
          { day: 20261222, ms: 5_400_000 },
        ]}
      />,
    );
    expect(chart).toContain("1 h 30 min in 2 days");
    expect(chart).toContain("Days follow the PC");
    expect(renderToStaticMarkup(<PlaytimeChart days={[{ day: 20261222, ms: 0 }]} />)).toContain("none in 1 days");
  });

  it("reads durations and details as people do", () => {
    expect([0, 1, 60_000, 3_600_000, 5_460_000].map(fmtDuration)).toEqual([
      "none",
      "under 1 min",
      "1 min",
      "1 h",
      "1 h 31 min",
    ]);
    expect(activityDetail("restart", "crash")).toBe("Crashed");
    expect(activityDetail("tuned", "ramp:x")).toBeNull();
    expect(activityDetail("drop", "Lost connection")).toBe("Lost connection");
  });

  it("skips kinds it doesn't know and refuses damaged answers", () => {
    const event = { id: 1, at: 1, accountId: null, kind: "launch", detail: null };
    const page = parseHistory({ history: { events: [event, { ...event, id: 2, kind: "somethingNew" }], next: 1 } });
    expect([page.events.length, page.next]).toEqual([1, 1]);
    expect(() => parseHistory({ history: { events: [{ id: "1" }], next: null } })).toThrow();
    expect(() => parsePlaytime({ days: [{ day: "x", ms: 1 }] })).toThrow();
    expect(() => parseCrash(null)).toThrow();
    expect(() => parseAccountSettings({ settings: {} })).toThrow();
  });
});

describe("a crash", () => {
  const crash: RemoteCrashDetail = {
    id: 1,
    accountId: 1,
    kind: "crash",
    at: 0,
    uptimeMs: 120_000,
    reason: null,
    verdict: "early",
    advice: { what: "What it is", todo: "What to do", fix: null },
    placeId: 5,
    game: null,
    log: { kind: "gone" },
  };
  const body = (log: RemoteCrashDetail["log"]) => renderToStaticMarkup(<CrashBody crash={{ ...crash, log }} />);

  it("shows its log, or says why there is none", () => {
    expect(body({ kind: "gone" })).toContain("Roblox already deleted this log");
    expect(body({ kind: "needsControl" })).toContain("Full control");
    expect(body({ kind: "lines", lines: ["<b>one</b>", "two"] })).toContain("&lt;b&gt;one&lt;/b&gt;\ntwo");
    expect(body({ kind: "gone" })).toMatch(/2 min.*Place 5.*closed within 30 seconds.*What it is.*What to do/s);
  });
});

describe("account settings", () => {
  const pcOff = { own: "sameAsPc", pc: false } as const;
  const settings: RemoteAccountSettings = {
    accountId: 1,
    fpsCap: null,
    inheritedFpsCap: 20,
    fullQuality: false,
    groupFullQuality: true,
    main: false,
    rejoinSameServer: false,
    groupRejoinSameServer: false,
    antiAfk: true,
    lowGraphics: { own: "sameAsPc", pc: true },
    lighterRendering: pcOff,
    muteOnLaunch: { own: "off", pc: true },
    minimizeOnLaunch: pcOff,
  };

  it("tell apart what the account, its group and the PC decide", () => {
    const form = renderToStaticMarkup(<SettingsForm s={settings} disabled={false} limited={false} onChange={noop} />);
    expect(form).toContain("20 FPS, as set on the PC");
    expect(form).toContain("On for its whole group");
    expect(form).toContain("PC setting (on)");
    expect(form).toContain("except Anti-AFK");
    expect(
      renderToStaticMarkup(<SettingsForm s={settings} disabled limited={false} onChange={noop} />).match(
        /disabled=""/g,
      )!.length,
    ).toBeGreaterThanOrEqual(10);
    const limited = renderToStaticMarkup(<SettingsForm s={settings} disabled={false} limited onChange={noop} />);
    expect(limited).toContain("can&#x27;t change MAIN");
  });
});

describe("a screenshot file name", () => {
  const at = new Date(2026, 0, 5, 7, 8, 9);
  it("has the account and the time, and nothing a file system refuses", () => {
    expect(pictureName("Main Alt_1", at)).toBe("RoALT Main Alt_1 2026-01-05 07-08-09.jpg");
    expect(pictureName('../a:b*?"', at)).toBe("RoALT ab 2026-01-05 07-08-09.jpg");
    expect(pictureName("///", at)).toBe("RoALT 2026-01-05 07-08-09.jpg");
  });
});
