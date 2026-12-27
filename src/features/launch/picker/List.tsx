import { useState } from "react";
import { t } from "../../../i18n";
import { accountName, Avatar, Status } from "../../accounts/shared";
import { matches, type Picks } from "./picks";
import { Search } from "./Search";

export function List({ accounts, picked, onPicked, label }: Picks) {
  const [q, setQ] = useState("");
  const needle = q.trim().toLowerCase();
  const shown = needle ? accounts.filter((a) => matches(a, needle)) : accounts;
  const has = new Set(picked);
  return (
    <div className="flex flex-col gap-1.5">
      {accounts.length > 12 && <Search value={q} onChange={setQ} />}
      <div role="group" aria-label={label} className="well scroll max-h-[208px] p-1.5">
        {!accounts.length ? (
          <p className="p-3 text-fg-2">{t("launch.fav.noAccounts")}</p>
        ) : (
          !shown.length && <p className="p-3 text-fg-2">{t("accounts.noMatch")}</p>
        )}
        {shown.map((a) => (
          <label
            key={a.id}
            className="flex items-center gap-2.5 min-h-11 px-2.5 rounded-[10px] cursor-pointer hover:bg-hover has-[:checked]:bg-sel"
          >
            <input
              type="checkbox"
              className="cb"
              checked={has.has(a.id)}
              onChange={() => onPicked(has.has(a.id) ? picked.filter((id) => id !== a.id) : [...picked, a.id])}
            />
            <Avatar account={a} size={20} />
            <span className="flex-1 min-w-0 truncate">{accountName(a)}</span>
            <span className="flex justify-end min-w-0 max-w-[45%] text-xs">
              <Status status={a.status} />
            </span>
          </label>
        ))}
      </div>
    </div>
  );
}
