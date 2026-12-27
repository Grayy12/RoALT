import { t } from "../../../i18n";
import { Icon } from "../../../ui/Icon";
import { MenuCheckItem, Popover, useAnchor } from "../../../ui/Popover";
import { colLabel, COLS, type Col } from "../columns";

export function ColumnPicker({ cols, setCols }: { cols: Col[]; setCols: (cols: Col[]) => void }) {
  const colsMenu = useAnchor();
  const has = (c: Col) => cols.includes(c);
  return (
    <>
      <button
        type="button"
        className="chip"
        popoverTarget="account-cols"
        style={colsMenu.style}
        data-on={cols.length > 0 || undefined}
        aria-haspopup="menu"
      >
        <Icon name="grid" size={14} />
        {t("accounts.columns")}
        <Icon name="chevron" size={12} />
      </button>
      <Popover id="account-cols" anchor={colsMenu.name} role="menu" label={t("accounts.columns")}>
        {COLS.map((c) => (
          <MenuCheckItem
            key={c.id}
            checked={has(c.id)}
            onChange={(on) =>
              setCols(
                on ? COLS.map((x) => x.id).filter((id) => id === c.id || has(id)) : cols.filter((id) => id !== c.id),
              )
            }
          >
            {colLabel(c.id)}
          </MenuCheckItem>
        ))}
      </Popover>
    </>
  );
}
