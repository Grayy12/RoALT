import { t } from "../../../i18n";
import { Icon } from "../../../ui/Icon";
import { MenuRadioItem, Popover, useAnchor } from "../../../ui/Popover";
import { FILTERS, type Filter } from "./accountFilters";

export function StatusFilter({
  filter,
  setFilter,
  counts,
}: {
  filter: Filter;
  setFilter: (f: Filter) => void;
  counts: Record<Filter, number>;
}) {
  const statusMenu = useAnchor();
  return (
    <>
      <button
        type="button"
        className="chip"
        popoverTarget="status-filter"
        style={statusMenu.style}
        data-on={filter !== "all" || undefined}
        aria-haspopup="menu"
      >
        <Icon name="sliders" size={14} />
        {filter === "all" ? t("accounts.filter.status") : t(FILTERS.find((f) => f.key === filter)!.label)}
        <Icon name="chevron" size={12} />
      </button>
      <Popover id="status-filter" anchor={statusMenu.name} role="menu" label={t("accounts.filter.status")}>
        {FILTERS.map((f) => (
          <MenuRadioItem
            key={f.key}
            checked={filter === f.key}
            onSelect={() => {
              setFilter(f.key);
              document.getElementById("status-filter")?.hidePopover();
            }}
          >
            <span className="flex items-baseline justify-between gap-4">
              <span className="truncate">{t(f.label)}</span>
              <span className="text-[12px] text-fg-3 tabular-nums">{counts[f.key]}</span>
            </span>
          </MenuRadioItem>
        ))}
      </Popover>
    </>
  );
}
