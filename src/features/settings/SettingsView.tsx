import "./settings.css";
import { useDeferredValue, useLayoutEffect, useRef, useState } from "react";
import { AnimatePresence, motion } from "motion/react";
import { useNavigationRequests } from "../../app/navigation";
import { t } from "../../i18n";
import { Input } from "../../ui/Field";
import { prefersReducedMotion, RISE, SPRING, TWEEN } from "../../ui/motion";
import { useStored } from "../../ui/stored";
import { ReviewProvider } from "../performance/panels";
import type { SettingsArea } from "./areas";
import { drawForGlide, jumpTo, requestJump } from "./jump";
import { Renderers, RowsScope, useCtx } from "./kit/SettingRow";
import { shown } from "./registry";
import { search, type HitGroup } from "./search";
import { blockOf, FIRST, lastBlock, type By } from "./view/blocks";
import { Drawing, type Drawer } from "./view/Drawing";
import { Page } from "./view/Page";
import { drawnFor } from "./view/parts";
import { Results } from "./view/Results";
import { Side } from "./view/Side";
import { isRow, RENDERERS } from "./renderers";

type Find = { q: string; found: HitGroup[] | null };
const NO_FIND: Find = { q: "", found: null };

export function SettingsView({ area }: { area?: SettingsArea | null }) {
  const ctx = useCtx();
  const main = useRef<HTMLElement>(null);
  const [by, setBy] = useStored<By>(
    "roalt.settingsBy",
    (s) => (s === "goals" ? "goals" : "areas"),
    (v) => v,
  );
  const [find, setFind] = useState(NO_FIND);
  const q = find.q;
  const deferred = useDeferredValue(find);
  const { q: foundQ, found } = find.found ? deferred : find;
  const groups =
    found?.map((g) => ({ ...g, hits: g.hits.filter((h) => shown(h.row, ctx)) })).filter((g) => g.hits.length) ?? null;
  const hits = groups?.reduce((n, g) => n + g.hits.length, 0) ?? 0;
  const first = groups?.[0]?.hits[0]?.row;
  const searching = !!groups;
  const draw = useRef<Drawer | null>(null);

  const gliding = useRef(false);
  const look = useRef(() => {});
  const column = useRef<HTMLDivElement>(null);
  const show = (key: string, glide: boolean) => {
    const el = main.current;
    const col = column.current;
    const block = el?.querySelector<HTMLElement>(`[data-block="${key}"]`);
    if (!el || !col || !block) return null;
    const smooth = glide && !prefersReducedMotion();
    const release = smooth ? drawForGlide(el, block) : () => {};
    let y = 0;
    for (let n: HTMLElement | null = block; n && n !== col; n = n.offsetParent as HTMLElement | null) y += n.offsetTop;
    const top =
      col.getBoundingClientRect().top -
      el.getBoundingClientRect().top +
      el.scrollTop +
      y -
      parseFloat(getComputedStyle(el).paddingTop);
    el.scrollTo({ top, behavior: smooth ? "smooth" : "instant" });
    if (!smooth) return block;
    gliding.current = true;
    const landed = () => {
      clearTimeout(timer);
      el.removeEventListener("scrollend", landed);
      release();
      gliding.current = false;
      look.current();
    };
    const timer = setTimeout(landed, 1500);
    el.addEventListener("scrollend", landed);
    return block;
  };
  const reach = (key: string, glide: boolean) => {
    const block = show(key, glide);
    if (!block) return false;
    block.tabIndex = -1;
    block.focus({ preventScroll: true });
    return true;
  };

  const wanted = useRef<{ key: string; glide: boolean } | null>(null);
  const go = (key: string) => {
    const need = drawnFor(by, key);
    const d = draw.current;
    if (d && need <= d.count && reach(key, true)) return;
    wanted.current = { key, glide: !find.found };
    d?.drawTo(need);
    setFind(NO_FIND);
  };
  const settle = () => {
    if (wanted.current && reach(wanted.current.key, wanted.current.glide)) wanted.current = null;
  };
  const drew = useRef(settle);
  useLayoutEffect(() => {
    drew.current = settle;
    settle();
  });
  useLayoutEffect(() => {
    if (area) reach(blockOf(area, by), false);
    else if (lastBlock && lastBlock !== FIRST[by]) show(lastBlock, false);
    draw.current?.fill();
  }, []);
  useNavigationRequests((r) => {
    if (r.view !== "settings") return;
    if (r.area) go(blockOf(r.area, by));
    else if (find.found) setFind(NO_FIND);
  });

  const regroup = (next: By) => {
    setBy(next);
    setFind(NO_FIND);
    main.current?.scrollTo({ top: 0, behavior: "instant" });
  };

  return (
    <main ref={main} className="scroll flex-1 min-w-0 page">
      <Renderers value={RENDERERS}>
        <RowsScope>
          <ReviewProvider>
            <div className="set-map" data-by={by}>
              <Side main={main} gliding={gliding} look={look} by={by} onBy={regroup} searching={searching} onGo={go}>
                <Input
                  id="settings-search"
                  type="search"
                  leading="search"
                  data-find
                  aria-label={t("settings.searchLabel")}
                  placeholder={t("settings.searchPlaceholder")}
                  value={q}
                  onChange={(e) =>
                    setFind({ q: e.target.value, found: e.target.value.trim() ? search(e.target.value, ctx) : null })
                  }
                  onKeyDown={(e) => {
                    if (e.key === "Escape" && q) {
                      e.stopPropagation();
                      setFind(NO_FIND);
                    } else if (e.key === "Enter" && first) {
                      e.preventDefault();
                      (isRow(first) ? requestJump : jumpTo)(first.id);
                    }
                  }}
                />
                <p role="status" className="sr-only">
                  {groups &&
                    (hits
                      ? t("settings.searchCount", { count: hits })
                      : t("settings.searchNone", { q: foundQ.trim() }))}
                </p>
              </Side>
              <div ref={column} className="relative min-w-0">
                <h1 className={groups ? "page-title set-area-title" : "sr-only"}>{t("settings.title")}</h1>
                <Drawing
                  by={by}
                  from={drawnFor(by, area ? blockOf(area, by) : lastBlock)}
                  main={main}
                  searching={searching}
                  api={draw}
                  drew={drew}
                >
                  <AnimatePresence mode="popLayout" initial={false}>
                    <motion.div
                      key={groups ? "search" : by}
                      initial={{ opacity: 0, y: RISE.md }}
                      animate={{ opacity: 1, y: 0, transition: SPRING.smooth }}
                      exit={{ opacity: 0, transition: TWEEN.exit }}
                    >
                      {groups ? <Results q={foundQ} groups={groups} /> : <Page by={by} />}
                    </motion.div>
                  </AnimatePresence>
                </Drawing>
              </div>
            </div>
          </ReviewProvider>
        </RowsScope>
      </Renderers>
    </main>
  );
}
