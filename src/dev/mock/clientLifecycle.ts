import { emit } from "@tauri-apps/api/event";
import type { Instance, LaunchTarget } from "../../api";
import type { ReasonAdvice } from "../../bindings/ReasonAdvice";
import { accounts, find } from "./accounts";
import { batch } from "./batchProgress";
import { fakeGame } from "./games";
import { GPUS } from "./gpuAdapters";
import { groups } from "./groups";
import { crashes } from "./history";
import { endInstance, instances, instancesChanged } from "./instances";
import { retakeLock, singleton } from "./multiInstance";
import { gameRules } from "./performanceProfiles";
import { settings } from "./settings";
import { tunerPick } from "./tunerState";

function fpsInForce(
  accountId: number,
  placeId: number | null,
  fpsCap: number | null,
): Pick<Instance, "fpsInForce" | "fpsSource"> {
  const a = find(accountId);
  const group = groups.find((g) => a?.groupIds.includes(g.id) && g.defaults.fpsCap)?.defaults.fpsCap;
  const universeId = placeId == null ? null : fakeGame(placeId).universeId;
  const rule = gameRules.find((r) => r.universeId === universeId)?.profile.fpsCap;
  const layers = [
    [fpsCap, "explicit"],
    [a?.fpsCap, "own"],
    [a?.profile?.fpsCap, "profile"],
    [rule, "rule"],
    [group, "group"],
  ] as const;
  const [fps, source] = layers.find(([f]) => f != null) ?? [settings.fpsCap, "global" as const];
  const picked = fps ? undefined : tunerPick(accountId, universeId)?.fpsCap;
  return fps
    ? { fpsInForce: fps, fpsSource: source }
    : picked
      ? { fpsInForce: picked, fpsSource: "tuner" }
      : { fpsInForce: null, fpsSource: "roblox" };
}

export function track(
  accountId: number,
  pid: number,
  target: LaunchTarget,
  placeId: number | null,
  viaBootstrapper: boolean,
  rejoins = 0,
  fpsCap: number | null = null,
) {
  if (!singleton.lockHeld) for (const old of instances) endInstance(old.id, "Replaced by another Roblox client");
  const gpu = accounts.find((a) => a.id === accountId)?.profile?.gpu ?? settings.gpu;
  const i: Instance = {
    id: crypto.randomUUID(),
    accountId,
    pid,
    state: "starting",
    target,
    placeId,
    jobId: null,
    startedAt: Date.now(),
    endedAt: null,
    viaBootstrapper,
    note: null,
    rejoins,
    limits: { cpuCap: null, eco: false, trimEveryMin: null, affinity: null },
    antiAfk: true,
    afkAt: null,
    throttled: false,
    micro: false,
    fpsCap,
    relaunching: false,
    relaunchProblem: null,
    signInProblem: false,
    appliedLimits: { cpuCap: 25, eco: true, affinity: null, trimEveryMin: 15 },
    held: false,
    advice: null,
    next: [],
    gpu: gpu === "auto" ? null : gpu,
    gpuAdapter: GPUS[1].name,
    ...fpsInForce(accountId, placeId, fpsCap),
    tuned: null,
  };
  instances.push(i);
  if (!singleton.lockHeld) singleton.eventHolder = i.id;
  instancesChanged();
  const step = (ms: number, f: () => void) =>
    setTimeout(() => {
      if (i.state !== "exited") {
        f();
        instancesChanged();
      }
    }, ms);
  step(1500, () => {
    i.state = "joining";
  });
  step(4000, () => {
    if (target.kind === "home") {
      i.state = "atHome";
      return;
    }
    i.state = "inGame";
    i.jobId = target.kind === "server" ? target.jobId : crypto.randomUUID();
    i.placeId ??= 1818;
    if (accountId === 1)
      i.next = [
        { kind: "antiAfk", at: Date.now() + 180_000 },
        { kind: "restart", at: Date.now() + 4_320_000 },
      ];
  });
  if (accountId === 3 && rejoins === 0) setTimeout(() => kick(i), 24_000);
  return i;
}

const IDLE: ReasonAdvice = {
  what: "idle for 20 minutes",
  todo: "Roblox removes players who are idle for 20 minutes. Turn on anti-AFK so RoALT keeps this client active.",
  fix: "antiAfk",
};
function kick(i: Instance) {
  if (i.state === "exited") return;
  i.state = "disconnected";
  i.advice = IDLE;
  crashes.unshift({
    id: crashes.length + 1,
    instanceId: i.id,
    accountId: i.accountId,
    kind: "disconnect",
    at: Date.now(),
    uptimeMs: Date.now() - i.startedAt,
    reason: "Sending disconnect with reason: 278",
    placeId: i.placeId,
    hasLog: true,
    verdict: "disconnect",
    advice: IDLE,
  });
  instancesChanged();
  if (!settings.autoRejoin || i.held || find(i.accountId)?.allowDisconnect) return;
  setTimeout(() => {
    const a = find(i.accountId);
    if (i.state !== "disconnected") return;
    const busy = instances.some(
      (x) => x.id !== i.id && x.accountId === i.accountId && x.state !== "exited" && x.state !== "disconnected",
    );
    if (!a || !settings.autoRejoin || (batch && !batch.done) || busy) return;
    endInstance(i.id, "Closed");
    void emit("app://notice", {
      error: false,
      message: `${a.alias || a.displayName} was disconnected and is rejoining.`,
    });
    retakeLock();
    track(
      a.id,
      14000 + Math.floor(Math.random() * 9000),
      i.target,
      i.placeId,
      i.viaBootstrapper,
      i.rejoins + 1,
      i.fpsCap,
    );
  }, settings.launchDelayMs);
}

setInterval(() => {
  if (!settings.antiAfk.enabled) return;
  const due = instances.filter((i) => i.state === "inGame" && i.antiAfk);
  due.forEach((i) => (i.afkAt = Date.now()));
  if (due.length) instancesChanged();
}, 20_000);
