import type { ReactNode, RefObject } from "react";
import { t } from "../../../i18n";
import { rovingKeys } from "../../../ui/a11y";
import { Segmented } from "../../../ui/controls";
import { Icon } from "../../../ui/Icon";
import { Collapse } from "../../../ui/motion";
import { AREAS } from "../areas";
import { GOALS } from "../goals";
import { useScopeCtx } from "../kit/SettingRow";
import { entry, shown } from "../registry";
import { FIRST, type By } from "./blocks";
import { useBlockInView } from "./useBlockInView";

export function Side({
  main,
  gliding,
  look,
  by,
  onBy,
  searching,
  onGo,
  children,
}: {
  main: RefObject<HTMLElement | null>;
  gliding: RefObject<boolean>;
  look: RefObject<() => void>;
  by: By;
  onBy: (by: By) => void;
  searching: boolean;
  onGo: (block: string) => void;
  children: ReactNode;
}) {
  const ctx = useScopeCtx();
  const [at, setAt] = useBlockInView({ main, gliding, look, by, searching });

  const pick = (key: string) => {
    setAt(key);
    onGo(key);
  };
  const area = at.split("/")[0];
  const stop = searching ? FIRST[by] : at;
  const tab = (key: string) => (key === stop ? 0 : -1);

  return (
    <nav className="set-side" aria-label={t("settings.title")}>
      {children}
      <Segmented
        label={t("settings.by.label")}
        className="set-by"
        value={by}
        onChange={onBy}
        options={[
          { value: "areas", label: t("settings.by.areas") },
          { value: "goals", label: t("settings.by.goals") },
        ]}
      />
      {by === "goals" && (
        <p id="set-lead" className="set-lead">
          {t("settings.goals.lead")}
        </p>
      )}
      <ul
        className="set-nav"
        aria-labelledby={by === "goals" ? "set-lead" : undefined}
        onKeyDown={(e) => void rovingKeys(e, "button", "vertical")}
      >
        {by === "goals"
          ? GOALS.map((g) => (
              <li key={g.id}>
                <button
                  type="button"
                  className="set-nav-item"
                  tabIndex={tab(`goal/${g.id}`)}
                  aria-current={!searching && at === `goal/${g.id}` ? "location" : undefined}
                  onClick={() => pick(`goal/${g.id}`)}
                >
                  <Icon name={g.icon} size={16} />
                  {t(g.title)}
                </button>
              </li>
            ))
          : AREAS.map((a) => {
              const here = !searching && area === a.id;
              return (
                <li key={a.id}>
                  <button
                    type="button"
                    className="set-nav-item"
                    tabIndex={tab(`${a.id}/0`)}
                    aria-current={here ? "true" : undefined}
                    onClick={() => pick(`${a.id}/0`)}
                  >
                    <Icon name={a.icon} size={16} />
                    {t(a.label)}
                  </button>
                  {a.groups.length > 1 && (
                    <Collapse open={here}>
                      <ul className="set-nav-subs">
                        {a.groups.map((g, i) => {
                          if (!g.panel && g.ids.length > 0 && g.ids.every((id) => !shown(entry(id), ctx))) return null;
                          return (
                            <li key={i}>
                              <button
                                type="button"
                                className="set-nav-sub"
                                tabIndex={i ? tab(`${a.id}/${i}`) : -1}
                                aria-current={at === `${a.id}/${i}` ? "location" : undefined}
                                onClick={() => pick(`${a.id}/${i}`)}
                              >
                                {g.label &&
                                  t(
                                    g.label === "performance.os.title"
                                      ? ctx.caps.os === "macos"
                                        ? "performance.os.titleMac"
                                        : ctx.caps.os === "linux"
                                          ? "performance.os.titleLinux"
                                          : g.label
                                      : g.label,
                                  )}
                              </button>
                            </li>
                          );
                        })}
                      </ul>
                    </Collapse>
                  )}
                </li>
              );
            })}
      </ul>
    </nav>
  );
}
