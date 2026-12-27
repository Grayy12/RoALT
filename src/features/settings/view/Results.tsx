import { memo, useMemo } from "react";
import { t } from "../../../i18n";
import { ListPresence } from "../../../ui/motion";
import { EntryRow, SearchHits } from "../kit/SettingRow";
import { isRow } from "../renderers";
import { keyOf, placeNames, type HitGroup } from "../search";
import { LinkRow } from "./LinkRow";

export function Results({ q, groups }: { q: string; groups: HitGroup[] }) {
  const moreIds = groups.flatMap((g) => g.hits.filter((h) => h.where === "more").map((h) => h.via.id)).join(" ");
  const more = useMemo(() => new Set(moreIds.split(" ")), [moreIds]);
  if (!groups.length) return <p className="empty enter">{t("settings.searchNone", { q: q.trim() })}</p>;
  return (
    <SearchHits value={more}>
      <ListPresence
        items={groups}
        getKey={(g) => keyOf(g.place)}
        className="set-results"
        render={(g) => <ResultGroup group={g} />}
      />
    </SearchHits>
  );
}

const hitIds = (g: HitGroup) => g.hits.map((h) => h.row.id).join(" ");

const ResultGroup = memo(
  function ResultGroup({ group }: { group: HitGroup }) {
    return (
      <section className="set-section">
        <h2 className="section-title set-heading">{placeNames(group.place).join(" · ")}</h2>
        <ListPresence
          items={group.hits}
          getKey={(h) => h.row.id}
          className="panel set-group"
          itemClassName="set-wrap"
          render={(h) => (isRow(h.row) ? <EntryRow id={h.row.id} /> : <LinkRow row={h.row} />)}
        />
      </section>
    );
  },
  (a, b) => keyOf(a.group.place) === keyOf(b.group.place) && hitIds(a.group) === hitIds(b.group),
);
