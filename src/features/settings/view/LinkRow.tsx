import { SECTION_ICON, SECTION_VIEW, VIEW_NAME, type Section, type View } from "../../../app/navigation";
import { t } from "../../../i18n";
import { Icon, type IconName } from "../../../ui/Icon";
import { AREAS } from "../areas";
import { jumpTo } from "../jump";
import { useScopeCtx } from "../kit/SettingRow";
import { dyn, type Entry } from "../registry";

const VIEW_ICON = Object.fromEntries(
  (Object.keys(SECTION_VIEW) as Section[]).map((s) => [SECTION_VIEW[s], SECTION_ICON[s]]),
) as Partial<Record<View, IconName>>;

export function LinkRow({ row }: { row: Entry }) {
  const ctx = useScopeCtx();
  const place = row.place;
  const area = place.view === "settings" ? AREAS.find((a) => a.id === place.area) : undefined;
  return (
    <button type="button" className="set-row set-link" onClick={() => jumpTo(row.id)}>
      <span className="set-link-icon">
        <Icon name={area?.icon ?? VIEW_ICON[place.view] ?? "settings"} size={15} />
      </span>
      <span className="set-text">
        <span className="set-label block">{t(row.label)}</span>
        {row.hint && <span className="set-hint block">{dyn(row.hint, ctx)}</span>}
      </span>
      <span className="set-go">
        {t(area?.label ?? VIEW_NAME[place.view])}
        <Icon name="chevron" size={14} className="-rotate-90 rtl:rotate-90" />
      </span>
    </button>
  );
}
