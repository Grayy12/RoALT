import { emit } from "@tauri-apps/api/event";
import type { RampPlan } from "../../bindings/RampPlan";
import type { SuggestionChoice } from "../../bindings/SuggestionChoice";
import { fail, type Args, type NextHandler } from "./commandHandler";
import { answerSuggestion, findLimit, quickCheck } from "./tunerRuns";
import { tunerState } from "./tunerState";
import { tunerStatus } from "./tunerStatus";

export async function handleTuner(cmd: string, args: Args, next: NextHandler): Promise<unknown> {
  switch (cmd) {
    case "tuner_status":
      return tunerStatus();
    case "tuner_log":
      return tunerStatus()
        .decisions.filter((d) => args.beforeId == null || d.id < (args.beforeId as number))
        .slice(0, args.limit as number);
    case "tuner_forget":
      tunerState.tunerForgotAt = Date.now();
      tunerState.checkDone = null;
      void emit("tuner://changed");
      void emit("tuner://costs");
      return null;
    case "tuner_check":
      return quickCheck();
    case "tuner_ramp_start":
      return findLimit(args.plan as RampPlan);
    case "tuner_stop":
      if (tunerState.checkRun) tunerState.checkRun.stopped = true;
      if (tunerState.rampRun) tunerState.rampRun.stopped = true;
      return null;
    case "tuner_suggestion":
      return answerSuggestion(args.id as string, args.choice as SuggestionChoice);
    case "tuner_pick_remove": {
      const before = tunerState.launchPicks.length;
      tunerState.launchPicks = tunerState.launchPicks.filter((p) => p.universeId !== args.universeId);
      if (tunerState.launchPicks.length === before) return fail("invalid", "This game has no Tuner pick.");
      void emit("tuner://changed");
      return null;
    }
    default:
      return next(cmd, args);
  }
}
