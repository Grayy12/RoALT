import type { Instance } from "../../api";
import type { Exempt } from "../../bindings/Exempt";
import type { FrameWhy } from "../../bindings/FrameWhy";
import type { TunerDecision } from "../../bindings/TunerDecision";
import type { TunerPhase } from "../../bindings/TunerPhase";
import type { TunerPick } from "../../bindings/TunerPick";
import type { TunerStatus } from "../../bindings/TunerStatus";
import { accounts, find } from "./accounts";
import { frameTiming } from "./clientMetrics";
import { fakeGame } from "./games";
import { GPUS } from "./gpuAdapters";
import { instances } from "./instances";
import { settings } from "./settings";
import { checkProgress, rampProgress, tunerState } from "./tunerState";

const TUNER_PHASES: Record<string, TunerPhase> = {
  learning: "learning",
  steady: "steady",
  protecting: "protecting",
  easing: "easing",
  notalts: "notAlts",
  cpu: "protecting",
  watch: "protecting",
  ratelimited: "protecting",
  oldcaps: "steady",
  flapping: "easing",
  eco: "protecting",
};
const FORGET_LEARN_MS = 20_000;
const SUGGESTED: TunerPick = { fpsCap: 20, gpu: "powerSaving" };
const MAIN_WHY: Record<string, FrameWhy> = {
  vulkan: "noDxgi",
  minimized: "minimized",
  loading: "loading",
  denied: "noAccess",
  slow: "ok",
  held: "off",
};

export function tunerStatus(): TunerStatus {
  const { tunerForgotAt, checkRun, checkDone, rampRun, rampSteps, rampDone, launchPicks, suggestAnswered } = tunerState;
  const ask = new URLSearchParams(location.search);
  const scene = ask.get("tuner") ?? "demo";
  const mainArg = ask.get("main") ?? "";
  const why: FrameWhy = scene === "cpu" ? "off" : (MAIN_WHY[mainArg] ?? "ok");
  const mode = settings.tuner.mode;
  const running = instances.filter((i) => i.state !== "exited");
  const marked = accounts.some((a) => a.main);
  const main = running.find((i) => accounts.find((a) => a.id === i.accountId)?.main);
  const alts = running.filter((i) => i !== main);
  const relearning = tunerForgotAt !== null && Date.now() - tunerForgotAt < FORGET_LEARN_MS;
  const phase: TunerPhase =
    mode === "off"
      ? "off"
      : !marked
        ? "noMain"
        : !main
          ? "mainNotRunning"
          : mainArg === "held"
            ? "mainHeld"
            : why === "loading"
              ? "mainLoading"
              : rampRun
                ? "ramping"
                : alts.length === 0
                  ? "noAlts"
                  : checkRun
                    ? "checking"
                    : relearning
                      ? "learning"
                      : (TUNER_PHASES[scene] ?? "steady");
  const protecting = phase === "protecting" || phase === "easing";
  const frames = why === "ok";
  const cpuOnly = why === "noDxgi" || why === "noAccess" || why === "off" ? why : null;
  const slow = mainArg === "slow";
  const now = Date.now();
  const avg = slow ? 125 : 16.7;
  const history = Array.from({ length: 60 }, (_, k) => ({
    at: now - (60 - k) * 1000,
    frames: frames ? Math.round(1000 / avg) : 0,
    avgMs: frames ? avg + Math.sin(k / 4) : 0,
    p99Ms: frames ? avg * 1.3 + (k % 17 === 0 ? 40 : 0) : 0,
    maxMs: frames ? avg * 1.5 + (k % 17 === 0 ? 60 : 0) : 0,
    cpuPct: 55 + 10 * Math.sin(k / 9),
    levelSum: protecting && mode === "auto" && k > 40 ? 2 * alts.length : 0,
  }));
  const decision = (kind: TunerDecision["kind"], agoS: number, extra: Partial<TunerDecision> = {}): TunerDecision => ({
    id: 0,
    atMs: now - agoS * 1000,
    kind,
    would: mode === "watch",
    instanceId: null,
    accountId: null,
    from: 0,
    to: 0,
    cap: null,
    n: 0,
    cause: null,
    effect: null,
    context: null,
    relearn: null,
    check: null,
    ramp: null,
    pick: null,
    ...extra,
  });
  const one = (i: Instance, from: number, to: number) => ({ instanceId: i.id, accountId: i.accountId, from, to, n: 1 });
  const cause = !frames
    ? { signal: "cpu" as const, value: 93, usual: 75, threshold: 90 }
    : slow
      ? { signal: "rate" as const, value: 8, usual: 60, threshold: 51 }
      : { signal: "tail" as const, value: 41, usual: 21, threshold: 31.5 };
  const squeeze = (agoS: number) =>
    decision("squeeze", agoS, {
      n: alts.length,
      to: 2,
      cause,
      effect: mode === "auto" && frames ? { afterS: 12, tailBefore: 41, tailAfter: 24 } : null,
    });
  const easeGap = Math.min(15, 80 / Math.max(1, alts.length));
  const episode: TunerDecision[] =
    scene === "demo"
      ? [
          squeeze(140),
          ...(mode === "auto" ? alts.map((i, k) => decision("ease", 110 - k * easeGap, one(i, 2, 0))) : []),
          decision("released", 110 - alts.length * easeGap),
        ]
      : scene === "learning"
        ? []
        : [
            squeeze(protecting && scene !== "easing" && scene !== "flapping" ? 8 : 45),
            ...(phase === "easing" && mode === "auto" ? [decision("ease", 20, one(alts[0], 2, 0))] : []),
            ...(scene === "notalts"
              ? [
                  decision("notAlts", 30, {
                    n: alts.length,
                    from: 2,
                    to: 1,
                    context: "game",
                    effect: { afterS: 12, tailBefore: 38, tailAfter: 37 },
                  }),
                ]
              : []),
            ...(scene === "flapping" ? [decision("flapping", 6)] : []),
            ...(scene === "ratelimited" ? [decision("rateLimited", 4)] : []),
            ...(scene === "oldcaps" ? [decision("oldCaps", 50, { n: 2 })] : []),
            ...(scene === "cpu" ? [decision("cpuOnly", 70)] : []),
            ...(mainArg === "held" ? [decision("paused", 3)] : []),
          ];
  const forgot =
    tunerForgotAt === null ? [] : [decision("relearned", (now - tunerForgotAt) / 1000, { relearn: "asked" })];
  const checked = !checkDone
    ? []
    : [
        decision("checked", (now - checkDone.atMs) / 1000, {
          would: false,
          n: alts.length - 1,
          check: checkDone.check,
          effect: checkDone.check.verdict === "costs" ? { afterS: 50, tailBefore: 24, tailAfter: 19.7 } : null,
        }),
      ];
  const ramped = [
    ...rampSteps.map((r, k) =>
      decision("rampStep", (now - r.atMs) / 1000, {
        would: false,
        accountId: r.accountId,
        n: alts.length - rampSteps.length + k + 1,
        pick: r.pick,
      }),
    ),
    ...(rampDone
      ? [decision("rampDone", (now - rampDone.atMs) / 1000, { would: false, n: rampDone.n, ramp: rampDone.end })]
      : []),
  ];
  const applied = suggestAnswered?.pick
    ? [decision("applied", (now - suggestAnswered.atMs) / 1000, { would: false, pick: suggestAnswered.pick })]
    : [];
  const suggestPlace = alts.find((i) => i.placeId !== null)?.placeId ?? null;
  const suggestion =
    ask.get("suggest") === "1" && !suggestAnswered && mode !== "off" && suggestPlace !== null
      ? {
          id: `${suggestPlace}/20/powerSaving/shown`,
          placeId: suggestPlace,
          universeId: fakeGame(suggestPlace).universeId,
          pick: SUGGESTED,
          limit: "cpu" as const,
          savingPct: 34,
          more: 6,
        }
      : null;
  const suggested = suggestion ? [decision("suggested", 25, { would: false, pick: suggestion.pick })] : [];
  const decisions =
    !main || mode === "off" || (alts.length === 0 && !ramped.length)
      ? []
      : [
          ...episode,
          ...forgot,
          ...checked,
          ...ramped,
          ...suggested,
          ...applied,
          ...(scene === "learning" ? [] : [decision("learned", 300)]),
        ]
          .sort((a, b) => b.atMs - a.atMs)
          .map((d, k, all) => ({ ...d, id: all.length - k }));
  return {
    mode,
    phase,
    cpuOnly,
    frameTiming: mainArg === "denied" ? "needsAccess" : frameTiming(),
    main: !main
      ? null
      : {
          instanceId: main.id,
          fps: frames ? 1000 / avg : null,
          low: frames ? 1000 / (avg * 1.4) : null,
          tailMs: frames ? avg * 1.3 : null,
          usualTailMs: frames && scene !== "learning" ? (slow ? 20 : 21) : null,
          verdict: !frames || scene === "learning" ? null : protecting || slow ? "bad" : "smooth",
          cap: main.fpsInForce,
          capSource: main.fpsSource,
          frameWhy: why,
          history: phase === "mainHeld" ? [] : history,
        },
    alts: alts.map((i, k) => {
      const exempt: Exempt | null = i.held
        ? "held"
        : find(i.accountId)?.fullQuality
          ? "fullQuality"
          : i.limits.cpuCap !== null || i.limits.affinity !== null
            ? "manual"
            : null;
      const light = scene === "eco" || k % 3 === 2;
      const level = exempt || !protecting || relearning ? 0 : light ? 1 : 2;
      return {
        instanceId: i.id,
        level,
        top: light ? 1 : 3,
        cap: level >= 2 ? 8 : null,
        exempt,
        cost: light ? 2.5 : 6 + k,
      };
    }),
    decisions: decisions.slice(0, 20),
    load: {
      cpuPct: 48 + 10 * Math.sin(now / 7000),
      ramPct: 62,
      gpus:
        mode === "off"
          ? []
          : GPUS.map((g, k) => ({ name: g.name, kind: g.kind, pct: k ? 64 + 8 * Math.sin(now / 5000) : 12 })),
    },
    room: {
      more: checkDone ? 3 : running.length ? 4 : 9,
      limit: checkDone ? "smooth" : "ram",
      confidence: checkDone ? "measured" : "estimated",
    },
    run: checkProgress(now) ?? rampProgress(now),
    suggestion,
    picks: launchPicks,
  };
}
