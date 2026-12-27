import { AREAS, type SettingsArea } from "../areas";
import { GOALS } from "../goals";

export type By = "areas" | "goals";

export const FIRST: Record<By, string> = { areas: `${AREAS[0].id}/0`, goals: `goal/${GOALS[0].id}` };

export let lastBlock: string | null = null;

export function rememberBlock(key: string) {
  lastBlock = key;
}

export function blockOf(area: SettingsArea, by: By) {
  if (by === "areas") return `${area}/0`;
  const groups = AREAS.find((a) => a.id === area)!.groups;
  const row = groups.find((g) => !g.panel)?.ids[0];
  const panel = groups.find((g) => g.panel)?.panel;
  const goal = GOALS.find(
    (g) =>
      (row && (g.start.includes(row) || g.tune.includes(row))) ||
      (panel && (g.top?.includes(panel) || g.end?.includes(panel))),
  );
  return goal ? `goal/${goal.id}` : FIRST.goals;
}
