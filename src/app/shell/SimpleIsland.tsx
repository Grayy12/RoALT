import type { ReactNode } from "react";
import { useInstances } from "../../data";
import { t } from "../../i18n";
import { isRunning } from "../../features/launch/Running";
import type { SimpleTab } from "../../features/simple/SimpleView";
import { Island } from "../../ui/island/Island";
import type { IslandLeaf, IslandModel } from "../../ui/island/model";
import { shortcutFor, type View } from "../navigation";
import { SIMPLE_NAME } from "./simpleName";

export function SimpleIsland({
  tab,
  setTab,
  live,
}: {
  tab: SimpleTab;
  setTab: (t: SimpleTab) => void;
  live: ReactNode;
}) {
  const instances = useInstances().data ?? [];
  const runningCount = instances.filter(isRunning).length || undefined;
  const simpleLeaf = (id: SimpleTab, icon: IslandLeaf["icon"], shortcut: View, count?: number): IslandLeaf => ({
    id,
    icon,
    count,
    label: t(SIMPLE_NAME[id]),
    shortcut: shortcutFor(shortcut),
    current: tab === id,
    alwaysNamed: true,
    onSelect: () => setTab(id),
  });
  const simpleModel: IslandModel = {
    label: t("app.sections"),
    main: [],
    mainOrder: { ids: [], onOrder: () => {} },
    groups: [],
    end: [
      simpleLeaf("play", "play", "launch"),
      simpleLeaf("running", "grid", "dashboard", runningCount),
      simpleLeaf("settings", "settings", "settings"),
    ],
  };
  return <Island key="false" model={simpleModel} live={live} />;
}
