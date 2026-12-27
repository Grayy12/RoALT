import type { ComponentType, ReactNode } from "react";
import { BenchPanel, GameRulesPanel, PresetsPanel, SharePanel } from "../../performance/panels";
import { OsChecksPanel } from "../../performance/OsChecks";
import { CapacityPanel } from "../../performance/Capacity";
import { RemotePanel } from "../../remote/RemotePanel";
import { TimetablePanel } from "../../timetable/TimetablePanel";
import { AREAS, type Panel } from "../areas";
import { GOALS } from "../goals";
import { SettingSection } from "../kit/SettingSection";
import type { By } from "./blocks";
import { GoalLinks } from "./GoalLinks";
import { KeysPanel } from "./KeysPanel";

const PANELS: Record<Panel, ComponentType<{ block?: string }>> = {
  presets: PresetsPanel,
  bench: BenchPanel,
  capacity: CapacityPanel,
  windows: OsChecksPanel,
  share: SharePanel,
  gameRules: GameRulesPanel,
  timetable: TimetablePanel,
  remote: RemotePanel,
  keys: KeysPanel,
};
const panel = (name: Panel, block?: string) => {
  const Draw = PANELS[name];
  return <Draw key={name} block={block} />;
};

export type Part = { block?: string; draw: () => ReactNode };

export const PARTS: Record<By, Part[][]> = {
  areas: AREAS.map((a) =>
    a.groups.map((g, i) => {
      const block = i ? `${a.id}/${i}` : undefined;
      return {
        block,
        draw: () =>
          g.panel ? panel(g.panel, block) : <SettingSection sub label={g.label} ids={g.ids} block={block} />,
      };
    }),
  ),
  goals: GOALS.map((g) => [
    ...(g.top ?? []).map((p) => ({ draw: () => panel(p) })),
    ...(g.start.length ? [{ draw: () => <SettingSection sub label="settings.goals.start" ids={g.start} /> }] : []),
    ...(g.tune.length ? [{ draw: () => <SettingSection sub label="settings.goals.tune" ids={g.tune} /> }] : []),
    ...(g.end ?? []).map((p) => ({ draw: () => panel(p) })),
    ...(g.links.length
      ? [
          {
            draw: () => <GoalLinks start={g.start.length > 0} links={g.links} />,
          },
        ]
      : []),
  ]),
};

const CHAPTER: Record<By, (c: number) => string> = {
  areas: (c) => `${AREAS[c].id}/0`,
  goals: (c) => `goal/${GOALS[c].id}`,
};

function partsBefore(by: By) {
  const at = new Map<string, number>();
  let n = 0;
  PARTS[by].forEach((parts, c) => {
    at.set(CHAPTER[by](c), n);
    for (const p of parts) {
      if (p.block) at.set(p.block, n);
      n++;
    }
  });
  return { at, total: n };
}
export const PLACES: Record<By, ReturnType<typeof partsBefore>> = {
  areas: partsBefore("areas"),
  goals: partsBefore("goals"),
};
export const START: Record<By, number> = { areas: 1, goals: 1 };

export function drawnFor(by: By, key: string | null) {
  const at = key === null ? undefined : PLACES[by].at.get(key);
  return at === undefined ? START[by] : Math.max(START[by], at + 1);
}
