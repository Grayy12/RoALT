import { useState } from "react";
import type { AccountSummary } from "../../../api";
import { t } from "../../../i18n";
import { Input } from "../../../ui/Field";
import { useListbox } from "../../../ui/listbox";
import { Icon } from "../../../ui/Icon";
import { accountName, Avatar, Status } from "../../accounts/shared";
import { matches } from "./picks";

export function Menu({
  accounts,
  label,
  onPick,
  onAdd,
}: {
  accounts: AccountSummary[];
  label: string;
  onPick: (id: number) => void;
  onAdd: () => void;
}) {
  const [q, setQ] = useState("");
  const needle = q.trim().toLowerCase();
  const shown = needle ? accounts.filter((a) => matches(a, needle)) : accounts;
  const box = useListbox(shown.length, (i) => onPick(shown[i].id));
  return (
    <div className="flex flex-col gap-1">
      <Input
        leading="search"
        role="combobox"
        aria-expanded="true"
        aria-controls={box.listId}
        aria-autocomplete="list"
        aria-activedescendant={box.activeId}
        aria-label={t("accounts.filterLabel")}
        placeholder={t("accounts.filterPlaceholder")}
        autoComplete="off"
        value={q}
        onChange={(e) => {
          setQ(e.target.value);
          box.reset();
        }}
        onKeyDown={box.onKeyDown}
      />
      <ul id={box.listId} role="listbox" aria-label={label} className="scroll relative flex flex-col max-h-[280px]">
        {shown.map((a, i) => (
          <li key={a.id} {...box.option(i)} className="menu-item launch-option">
            <Avatar account={a} size={24} />
            <span className="flex-1 min-w-0 truncate">{accountName(a)}</span>
            {a.status !== "valid" && (
              <span className="flex min-w-0 text-xs">
                <Status status={a.status} />
              </span>
            )}
          </li>
        ))}
      </ul>
      {!shown.length && (
        <p role="status" className="px-2.5 py-2 text-[13px] text-fg-2">
          {t("accounts.noMatch")}
        </p>
      )}
      <div role="separator" className="menu-sep" />
      <button type="button" className="menu-item" onClick={onAdd}>
        <Icon name="plus" size={14} />
        {t("accounts.add.title")}
      </button>
    </div>
  );
}
