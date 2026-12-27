import { useState } from "react";
import { t } from "../../../i18n";
import { rovingKeys } from "../../../ui/a11y";
import { accountName, avatarColor } from "../../accounts/shared";
import { matches, type Picks } from "./picks";
import { Search } from "./Search";
import { useLive } from "./useLive";

export function Chips({ accounts, picked, onPicked, label }: Picks) {
  const live = useLive();
  const [q, setQ] = useState("");
  const [focusId, setFocusId] = useState<number | null>(null);
  const valid = accounts.filter((a) => a.status === "valid");
  if (!valid.length) return <span className="text-[13px] text-fg-2">{t("servers.noValidAccount")}</span>;
  const needle = q.trim().toLowerCase();
  const shown = needle ? valid.filter((a) => matches(a, needle)) : valid;
  const has = new Set(picked);
  const focusable = shown.some((a) => a.id === focusId) ? focusId : shown[0]?.id;
  return (
    <div className="flex flex-col gap-2 min-w-0">
      {valid.length > 12 && <Search value={q} onChange={setQ} />}
      <div
        role="group"
        aria-label={label}
        className="flex flex-wrap gap-1.5"
        onKeyDown={(e) => rovingKeys(e, "[data-tile]")}
      >
        {shown.map((a) => {
          const playing = live.has(a.id);
          return (
            <button
              key={a.id}
              type="button"
              data-tile
              className="chip chip-sm launch-chip"
              aria-pressed={has.has(a.id)}
              tabIndex={a.id === focusable ? 0 : -1}
              onFocus={() => setFocusId(a.id)}
              onClick={() =>
                onPicked(
                  has.has(a.id)
                    ? picked.filter((id) => id !== a.id)
                    : playing
                      ? [a.id]
                      : [...picked.filter((id) => !live.has(id)), a.id],
                )
              }
            >
              <span
                aria-hidden="true"
                className="w-2 h-2 rounded-full flex-none"
                style={{ background: avatarColor(a) }}
              />
              <span className="truncate">{accountName(a)}</span>
              {playing && <span className="font-normal">· {t("play.already")}</span>}
            </button>
          );
        })}
        {!shown.length && <span className="text-[13px] text-fg-2">{t("accounts.noMatch")}</span>}
      </div>
    </div>
  );
}
