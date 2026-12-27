import { useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";
import type { AccountSummary } from "../../api";
import { publicBlock, useBulk, useInstances, useMultiStatus, useNetwork, useSettings } from "../../data";
import { isRtl, t } from "../../i18n";
import { IconButton } from "../../ui/Button";
import { riseIn, useFlip, useFreshItems, useLiquid } from "../../ui/motion";
import { Popover, useAnchor } from "../../ui/Popover";
import { announce } from "../../ui/a11y";
import { accountName } from "../accounts/shared";
import { AccountPicker } from "../launch/AccountPicker";
import { LaunchButton } from "../launch/LaunchButton";
import { launchBlocked, launchEach, useLaunchActivity } from "../launch/launchQueue";
import { MultiNotice } from "../launch/MultiNotice";
import { isLive, isRunning } from "../launch/Running";
import { useNewsFeed } from "../news/news";
import { NewsView } from "../news/NewsView";
import { homeSorted, readyTabs, tabLaunch, type HomeActive, type HomeTab, type HomeTabs } from "./homeLayout";
import { TabBody } from "./accountTabs/TabBody";
import { tabKeys } from "./accountTabs/tabKeys";
import { LaunchMark, ReadyRing } from "./accountTabs/TabMarks";
import { Sortable } from "./Sortable";

const ADD = "home-tabs-add";
const tabId = (id: HomeActive) => `home-tab-${id ?? "overview"}`;

export function AccountTabs({
  accounts,
  home,
  onAdd,
  children,
}: {
  accounts: AccountSummary[];
  home: HomeTabs;
  onAdd: () => void;
  children: (extra: ReactNode) => ReactNode;
}) {
  const instances = useInstances().data ?? [];
  const multi = useMultiStatus().data;
  const batch = useBulk().data;
  const settings = useSettings().data;
  const network = useNetwork().data;
  const activity = useLaunchActivity();
  const side = settings?.tabLayout === "side";
  const strip = useRef<HTMLDivElement>(null);
  const tabDrop = useRef<HTMLSpanElement>(null);
  useLiquid(strip, tabDrop, ".tab:has(> [role=tab][aria-selected=true])", undefined, side);
  const row = useMemo(
    () => ({
      get current() {
        return strip.current?.querySelector<HTMLElement>(":scope > .sort-row") ?? null;
      },
    }),
    [],
  );
  const anchor = useAnchor();
  const [opened, setOpened] = useState(0);
  const [shown, setShown] = useState(false);
  const byId = new Map(accounts.map((a) => [a.id, a]));
  const { active } = home;
  const tabs = homeSorted(home.tabs, home.order).filter((tab) => byId.has(tab.accountId));
  const ids = tabs.map((tab) => tab.accountId);
  const hold = useFlip(row, { key: ids.join() });
  const fresh = useFreshItems(ids);
  const open = tabs.find((tab) => tab.accountId === active);
  const ready = readyTabs(tabs, byId, instances);
  const liveOf = (id: number) => instances.find((i) => i.accountId === id && isLive(i));
  const statusOf = (id: number) => tabLaunch(activity, id, !!liveOf(id));
  const replaces = (tab: HomeTab) => instances.some((i) => isRunning(i) && i.accountId !== tab.accountId);
  const allReplace = ready.some(replaces);
  const blockFor = (several: boolean, replacing: boolean) =>
    publicBlock(network, settings) ?? launchBlocked(several || (replacing && !!multi?.enabled), multi, batch);
  const allBlock = blockFor(ready.length > 1, allReplace);
  const multiWhy = launchBlocked(true, multi, null);
  const said = (why: string | null) => (why === multiWhy ? null : why);
  const free = accounts.filter((a) => !ids.includes(a.id));
  const news = useNewsFeed().unread;
  const showStrip = !side;
  const focusSelected = () =>
    requestAnimationFrame(() => strip.current?.querySelector<HTMLElement>("[role=tab][aria-selected=true]")?.focus());
  const hideAdd = () => document.getElementById(ADD)?.hidePopover();

  useEffect(() => {
    const el = strip.current;
    if (!el) return;
    const wheel = (e: WheelEvent) => {
      if (Math.abs(e.deltaX) > Math.abs(e.deltaY)) return;
      const end = el.scrollWidth - el.clientWidth;
      const at = Math.abs(el.scrollLeft);
      if (end <= 0 || (e.deltaY < 0 && at <= 0) || (e.deltaY > 0 && at >= end - 1)) return;
      e.preventDefault();
      el.scrollLeft += isRtl() ? -e.deltaY : e.deltaY;
    };
    el.addEventListener("wheel", wheel, { passive: false });
    return () => el.removeEventListener("wheel", wheel);
  }, [showStrip]);

  useEffect(() => {
    strip.current
      ?.querySelector("[role=tab][aria-selected=true]")
      ?.scrollIntoView({ block: "nearest", inline: "nearest" });
  }, [active]);

  useLayoutEffect(() => {
    fresh.forEach((id, n) => {
      const el = row.current?.querySelector(`:scope > [data-id="${id}"]`);
      if (el) riseIn(el, n);
    });
  }, [fresh.join()]);

  const plus = (
    <IconButton
      icon="plus"
      data-home-add
      label={free.length ? t("dashboard.tabs.add") : t("accounts.add.title")}
      popoverTarget={free.length ? ADD : undefined}
      onClick={free.length ? undefined : onAdd}
      style={anchor.style}
    />
  );
  const playAll = ready.length > 0 && (
    <LaunchButton
      label={t("launch.launchMany", { count: ready.length })}
      disabled={allBlock !== null}
      reason={said(allBlock)}
      shortcut={!open}
      onLaunch={() =>
        void launchEach(
          ready.map((tab) => ({
            account: byId.get(tab.accountId)!,
            where: { draft: tab.draft, setDraft: (f) => home.setDraft(tab.accountId, f) },
          })),
        )
      }
    />
  );

  return (
    <>
      {showStrip && (
        <div className="home-strip">
          <div
            ref={strip}
            role="tablist"
            aria-label={t("dashboard.tabs.label")}
            className="tab-strip"
            onKeyDown={tabKeys}
          >
            <span ref={tabDrop} aria-hidden="true" className="home-tab-on lq-drop" />
            <div className="tab">
              <button
                type="button"
                role="tab"
                id={tabId("news")}
                aria-selected={active === "news"}
                aria-controls="home-tab-panel"
                tabIndex={active === "news" ? 0 : -1}
                onClick={() => home.setActive("news")}
              >
                {t("news.tab")}
                {news > 0 && (
                  <span className="news-count" aria-label={t("news.unreadCount", { n: news })}>
                    {news}
                  </span>
                )}
              </button>
            </div>
            <div className="tab">
              <button
                type="button"
                role="tab"
                id={tabId(null)}
                aria-selected={active === null}
                aria-controls="home-tab-panel"
                tabIndex={active === null ? 0 : -1}
                onClick={() => home.setActive(null)}
              >
                {t("dashboard.tabs.overview")}
              </button>
            </div>
            <Sortable
              className="flex flex-none items-center gap-1"
              ids={ids}
              order={home.order}
              onOrder={(next) => {
                hold();
                home.setOrder(next);
              }}
              name={(id) => accountName(byId.get(id)!)}
              render={(id, drag) => {
                const a = byId.get(id)!;
                const tab = tabs.find((x) => x.accountId === id)!;
                const status = statusOf(id);
                const selected = active === id;
                const name = accountName(a);
                const busy =
                  status === "queued"
                    ? t("dashboard.tabs.queued")
                    : status === "launching"
                      ? t("launch.launching")
                      : null;
                const close = () => {
                  if (busy) return announce(busy);
                  home.close(id);
                  focusSelected();
                };
                return (
                  <div key={id} className="tab" data-flip data-id={id}>
                    <button
                      type="button"
                      role="tab"
                      id={tabId(id)}
                      aria-selected={selected}
                      aria-controls="home-tab-panel"
                      tabIndex={selected ? 0 : -1}
                      onClick={() => home.setActive(id)}
                      {...drag}
                      aria-keyshortcuts={`${drag["aria-keyshortcuts"]} Delete`}
                      onKeyDown={(e) => {
                        drag.onKeyDown(e);
                        if (e.key !== "Delete") return;
                        e.preventDefault();
                        close();
                      }}
                    >
                      <LaunchMark inst={liveOf(id)} status={status} />
                      <span className="truncate">{name}</span>
                      <ReadyRing on={ready.includes(tab)} />
                    </button>
                    <IconButton
                      icon="x"
                      size="sm"
                      iconSize={12}
                      className="home-tab-x"
                      tabIndex={-1}
                      label={t("dashboard.tabs.close", { name })}
                      aria-disabled={!!busy || undefined}
                      onClick={close}
                    />
                  </div>
                );
              }}
            />
          </div>
          {plus}
          {playAll && <div className="ms-auto">{playAll}</div>}
        </div>
      )}
      {side && open && playAll && <div className="flex justify-end">{playAll}</div>}
      {(open || ready.length > 1 || allReplace) && (
        <MultiNotice wanted={ready.length > 1} replaces={allReplace || (!!open && replaces(open))} />
      )}
      <div
        role={showStrip ? "tabpanel" : undefined}
        id="home-tab-panel"
        aria-labelledby={showStrip ? tabId(active) : undefined}
        className="flex flex-col gap-6 min-w-0"
      >
        {active === "news" ? (
          <NewsView />
        ) : open ? (
          <TabBody
            key={open.accountId}
            tab={open}
            account={byId.get(open.accountId)!}
            accounts={accounts}
            instances={instances}
            status={statusOf(open.accountId)}
            block={blockFor(false, replaces(open))}
            why={said(blockFor(false, replaces(open)))}
            onDraft={(f) => home.setDraft(open.accountId, f)}
          />
        ) : (
          children(side ? playAll : null)
        )}
      </div>
      <Popover
        id={ADD}
        anchor={anchor.name}
        role="dialog"
        label={t("dashboard.tabs.add")}
        className="home-add-pop"
        onToggle={(on) => {
          setShown(on);
          if (!on) return;
          setOpened((n) => n + 1);
          requestAnimationFrame(() => document.getElementById(ADD)?.querySelector<HTMLElement>("input")?.focus());
        }}
      >
        {shown && (
          <AccountPicker
            key={opened}
            variant="menu"
            accounts={free}
            label={t("dashboard.tabs.add")}
            onPick={(id) => {
              hideAdd();
              home.add(id);
              focusSelected();
            }}
            onAdd={() => {
              hideAdd();
              onAdd();
            }}
          />
        )}
      </Popover>
    </>
  );
}
