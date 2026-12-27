import type { CheckResult } from "../../bindings/CheckResult";
import type { LaunchPick } from "../../bindings/LaunchPick";
import type { RampEnd } from "../../bindings/RampEnd";
import type { RampPlan } from "../../bindings/RampPlan";
import type { TunerPick } from "../../bindings/TunerPick";
import type { TunerRun } from "../../bindings/TunerRun";
import { find } from "./accounts";
import { settings } from "./settings";

type TunerState = {
  tunerForgotAt: number | null;
  checkRun: { started: number; stopped: boolean } | null;
  checkDone: { atMs: number; check: CheckResult } | null;
  rampRun: { started: number; stopped: boolean; plan: RampPlan } | null;
  rampSteps: { atMs: number; accountId: number; pick: TunerPick | null }[];
  rampDone: { atMs: number; end: RampEnd; n: number } | null;
  launchPicks: LaunchPick[];
  suggestAnswered: { atMs: number; pick: TunerPick | null } | null;
};

export const tunerState: TunerState = {
  tunerForgotAt: null,
  checkRun: null,
  checkDone: null,
  rampRun: null,
  rampSteps: [],
  rampDone: null,
  launchPicks: [],
  suggestAnswered: null,
};

export const MEASURING = "RoALT is measuring. Wait or press Stop.";

export const CHECK_MS = 8000;
export const CHECK_STEPS = 5;
export function checkProgress(now: number): TunerRun | null {
  const { checkRun } = tunerState;
  if (!checkRun) return null;
  const elapsed = now - checkRun.started;
  return {
    kind: "check",
    step: Math.min(CHECK_STEPS, Math.floor(elapsed / (CHECK_MS / CHECK_STEPS)) + 1),
    of: CHECK_STEPS,
    etaS: Math.max(0, Math.ceil((CHECK_MS - elapsed) / 1000)),
  };
}

export const RAMP_STEP_MS = 2700;
export function rampProgress(now: number): TunerRun | null {
  const { rampRun } = tunerState;
  if (!rampRun) return null;
  const of = rampRun.plan.accountIds.length;
  const step = Math.min(of, Math.floor((now - rampRun.started) / RAMP_STEP_MS) + 1);
  return { kind: "ramp", step, of, etaS: (of - step + 1) * 90 };
}

export function tunerPick(accountId: number, universeId: number | null) {
  const a = find(accountId);
  return settings.tuner.mode === "off" || a?.main || a?.fullQuality
    ? undefined
    : tunerState.launchPicks.find((p) => p.universeId === universeId);
}
