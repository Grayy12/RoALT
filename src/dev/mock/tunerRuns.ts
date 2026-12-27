import { emit } from "@tauri-apps/api/event";
import type { CheckResult } from "../../bindings/CheckResult";
import type { RampPlan } from "../../bindings/RampPlan";
import type { SuggestionChoice } from "../../bindings/SuggestionChoice";
import type { TunerPhase } from "../../bindings/TunerPhase";
import { sleep } from "./clock";
import { fail } from "./commandHandler";
import { GPUS } from "./gpuAdapters";
import { CHECK_MS, CHECK_STEPS, MEASURING, RAMP_STEP_MS, tunerState } from "./tunerState";
import { tunerStatus } from "./tunerStatus";

const CHECKABLE: ReadonlySet<TunerPhase> = new Set(["learning", "steady", "protecting", "easing", "notAlts"]);
export async function quickCheck() {
  if (tunerState.checkRun) return fail("invalid", "A Quick check is already running.");
  const now = tunerStatus();
  if (!CHECKABLE.has(now.phase)) return fail("invalid", "Start MAIN and let it reach a game first.");
  if (now.cpuOnly) return fail("invalid", "Quick check needs MAIN's frame times, and they aren't coming in.");
  tunerState.checkRun = { started: Date.now(), stopped: false };
  void emit("tuner://changed");
  while (!tunerState.checkRun.stopped && Date.now() - tunerState.checkRun.started < CHECK_MS) {
    await sleep(CHECK_MS / CHECK_STEPS);
    void emit("tuner://changed");
  }
  const check: CheckResult = tunerState.checkRun.stopped
    ? { verdict: "stopped", costPct: null, spreadPct: null, unfrozen: [] }
    : { verdict: "costs", costPct: 18, spreadPct: 4, unfrozen: [3] };
  tunerState.checkDone = { atMs: Date.now(), check };
  tunerState.checkRun = null;
  void emit("tuner://changed");
  if (check.verdict === "costs") void emit("tuner://costs");
  return null;
}

const RAMP_LADDER = [60, 30, 20, 15, 10];
const RAMPABLE: ReadonlySet<TunerPhase> = new Set(["steady", "protecting", "easing", "noAlts"]);
export async function findLimit(plan: RampPlan) {
  if (tunerState.checkRun || tunerState.rampRun) return fail("invalid", MEASURING);
  const now = tunerStatus();
  if (now.phase === "learning" || now.phase === "notAlts")
    return fail("invalid", "Let the Tuner learn what is usual for MAIN first, about 20 seconds.");
  if (!RAMPABLE.has(now.phase)) return fail("invalid", "Start MAIN and let it reach a game first.");
  if (now.cpuOnly) return fail("invalid", "Find my limit needs MAIN's frame times, and they aren't coming in.");
  if (!plan.accountIds.length) return fail("invalid", "Pick at least one account.");
  const running = now.alts.length;
  tunerState.rampRun = { started: Date.now(), stopped: false, plan };
  tunerState.rampSteps = [];
  tunerState.rampDone = null;
  void emit("tuner://changed");
  void (async () => {
    const run = tunerState.rampRun!;
    const over = plan.accountIds.length >= 3 ? plan.accountIds.length - 1 : plan.accountIds.length;
    for (const [k, accountId] of plan.accountIds.slice(0, over).entries()) {
      await sleep(RAMP_STEP_MS);
      if (run.stopped) break;
      const pick = plan.alternate
        ? {
            fpsCap: RAMP_LADDER[k % RAMP_LADDER.length],
            gpu: GPUS.length > 1 ? (k % 2 ? ("highPerformance" as const) : ("powerSaving" as const)) : null,
          }
        : null;
      tunerState.rampSteps.push({ atMs: Date.now(), accountId, pick });
      void emit("tuner://changed");
    }
    if (!run.stopped && over < plan.accountIds.length) await sleep(RAMP_STEP_MS);
    tunerState.rampDone = {
      atMs: Date.now(),
      end: run.stopped ? "stopped" : over < plan.accountIds.length ? "smooth" : "allFit",
      n: running + tunerState.rampSteps.length,
    };
    tunerState.rampRun = null;
    void emit("tuner://changed");
  })();
  return null;
}

export function answerSuggestion(id: string, choice: SuggestionChoice) {
  const g = tunerStatus().suggestion;
  if (!g || g.id !== id) return fail("invalid", "This suggestion is no longer there.");
  tunerState.suggestAnswered = { atMs: Date.now(), pick: choice === "useNew" ? g.pick : null };
  if (choice === "useNew")
    tunerState.launchPicks = [
      ...tunerState.launchPicks.filter((p) => p.universeId !== g.universeId),
      { universeId: g.universeId!, placeId: g.placeId, fpsCap: g.pick.fpsCap, gpu: g.pick.gpu, at: Date.now() },
    ];
  void emit("tuner://changed");
  return null;
}
