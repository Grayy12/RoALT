import type { ReactNode } from "react";
import { usePlatformCaps } from "../../data";
import { t } from "../../i18n";
import { useSectionOrder } from "../../features/dashboard/homeLayout";
import { Island } from "../../ui/island/Island";
import type { IslandLeaf, IslandModel } from "../../ui/island/model";
import {
  MAIN_SECTIONS,
  requestNavigation,
  SECTION_ICON,
  SECTION_VIEW,
  shortcutFor,
  TOOL_SECTIONS,
  VIEW_NAME,
  type Section,
  type View,
} from "../navigation";

export function AdvancedIsland({
  view,
  accountCount,
  live,
  go,
  openServers,
  showAll,
}: {
  view: View;
  accountCount: number;
  live: ReactNode;
  go: (view: View) => void;
  openServers: () => void;
  showAll: () => void;
}) {
  const caps = usePlatformCaps();
  const [sectionOrder, setSectionOrder] = useSectionOrder();
  const leaf = (s: Section): IslandLeaf => {
    const v = SECTION_VIEW[s];
    return {
      id: s,
      icon: SECTION_ICON[s],
      label: t(VIEW_NAME[v]),
      shortcut: shortcutFor(v),
      current: view === v,
      count: s === "accounts" && accountCount > 0 ? accountCount : undefined,
      onSelect: () => (s === "servers" ? openServers() : s === "accounts" ? showAll() : go(v)),
    };
  };
  const toolSections = caps.mods ? TOOL_SECTIONS : TOOL_SECTIONS.filter((s) => s !== "mods");
  const model: IslandModel = {
    label: t("app.sections"),
    main: MAIN_SECTIONS.map(leaf),
    mainOrder: { ids: sectionOrder, onOrder: setSectionOrder },
    groups: [
      {
        id: "tools",
        icon: "tools",
        label: t("app.nav.moreTools"),
        children: toolSections.map(leaf),
        order: { ids: sectionOrder, onOrder: setSectionOrder },
      },
    ],
    end: [
      {
        id: "settings",
        icon: "settings",
        label: t("app.nav.settings"),
        shortcut: shortcutFor("settings"),
        current: view === "settings",
        onSelect: () => requestNavigation("settings"),
      },
    ],
  };
  return <Island key="true" model={model} live={live} />;
}
