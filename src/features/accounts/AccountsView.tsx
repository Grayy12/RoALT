import { useCallback, useEffect, useLayoutEffect, useMemo, useReducer, useRef, useState } from "react";
import { AnimatePresence, motion } from "motion/react";
import "./accounts.css";
import type { AccountSummary, Density, Group, VaultMode } from "../../api";
import { useInstances, usePresence, useUpdateAccount } from "../../data";
import { isRtl, t } from "../../i18n";
import { announce } from "../../ui/a11y";
import { Button } from "../../ui/Button";
import { Icon } from "../../ui/Icon";
import { SPRING, TWEEN, useReducedMotionFlag } from "../../ui/motion";
import { Divider, usePanelWidth } from "../../ui/Resizer";
import { toast } from "../../ui/Toast";
import { isLive } from "../launch/Running";
import { AccountMenu, type MenuAt } from "./AccountMenu";
import { AccountsTable } from "./AccountsTable";
import { AccountsToolbar, Counted } from "./AccountsToolbar";
import { countByFilter, inFilter, type Filter } from "./accountsView/accountFilters";
import { AccountSearch } from "./accountsView/AccountSearch";
import { ColumnPicker } from "./accountsView/ColumnPicker";
import { Empty } from "./accountsView/Empty";
import { StatusFilter } from "./accountsView/StatusFilter";
import { useAccountOrder } from "./accountsView/useAccountOrder";
import { useAccountShortcuts } from "./accountsView/useAccountShortcuts";
import { useAccountTicks } from "./accountsView/useAccountTicks";
import { useBefriend } from "./accountsView/useBefriend";
import { useColumnExtras } from "./accountsView/useColumnExtras";
import { useSignOutOthers } from "./accountsView/useSignOutOthers";
import { useValidateAccounts } from "./accountsView/useValidateAccounts";
import { BulkEditDialog } from "./BulkEditDialog";
import { colText, nextSort, sorted, useCols, useSort, type Col } from "./columns";
import { DetailPanel, type DetailTab } from "./DetailPanel";
import { ExportCookies } from "./ExportCookies";
import { GroupChips } from "./GroupsNav";
import { accountName, ago, useRemoveAccounts } from "./shared";
import { canSignInAgain, signInAgain } from "./SignInAgainDialog";

const SHEET = 760;

export function AccountsView({
  accounts,
  groups,
  density,
  vaultMode,
  clipboardSeconds,
  group,
  setGroup,
  selected,
  setSelected,
  onAdd,
  onLaunch,
}: {
  accounts: AccountSummary[];
  groups: Group[];
  density: Density;
  vaultMode: VaultMode;
  clipboardSeconds: number;
  group: number | null;
  setGroup: (id: number | null) => void;
  selected: number | null;
  setSelected: (id: number | null) => void;
  onAdd: () => void;
  onLaunch: (ids: number[]) => void;
}) {
  const detail = usePanelWidth("detail", 340, 280, 560);
  const update = useUpdateAccount();
  const reduced = useReducedMotionFlag();
  const main = useRef<HTMLElement>(null);
  const sheetRef = useRef<HTMLElement>(null);
  const [cols, setCols] = useCols();
  const [sort, setSort] = useSort();
  const [q, setQ] = useState("");
  const [filter, setFilter] = useState<Filter>("all");
  const [menu, setMenu] = useState<MenuAt | null>(null);
  const [tab, setTab] = useState<DetailTab>("overview");
  const [narrow, setNarrow] = useState(false);
  const [sheet, setSheet] = useState(false);
  const [editing, setEditing] = useState(false);
  const [exportIds, setExportIds] = useState<number[] | null | undefined>(undefined);
  const [now, tick] = useReducer(() => Date.now(), Date.now());
  const compact = density === "compact";
  const instances = useInstances().data;
  const live = useMemo(() => new Map((instances ?? []).filter(isLive).map((i) => [i.accountId, i])), [instances]);
  if (!narrow && sheet) setSheet(false);

  useEffect(() => {
    const timer = setInterval(tick, 60_000);
    return () => clearInterval(timer);
  }, []);
  useLayoutEffect(() => {
    const el = main.current;
    if (!el) return;
    setNarrow(el.offsetWidth < SHEET);
    const ro = new ResizeObserver(() => setNarrow(el.offsetWidth < SHEET));
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  const byId = useMemo(() => new Map(accounts.map((a) => [a.id, a])), [accounts]);
  const groupById = useMemo(() => new Map(groups.map((g) => [g.id, g])), [groups]);
  const { ordered, applyOrder } = useAccountOrder(accounts, byId);
  const inGroup = useMemo(
    () => (group === null || !groupById.has(group) ? ordered : ordered.filter((a) => a.groupIds.includes(group))),
    [group, groupById, ordered],
  );
  const needle = q.trim().toLowerCase();
  const matching = useMemo(
    () =>
      needle
        ? inGroup.filter((a) =>
            `${a.alias}\n${a.displayName}\n@${a.username}\n${a.userId}\n${a.notes}`.toLowerCase().includes(needle),
          )
        : inGroup,
    [inGroup, needle],
  );
  const presenceIds = useMemo(() => {
    const ids = inGroup
      .filter((a) => a.status === "valid")
      .map((a) => a.id)
      .sort((x, y) => x - y);
    return filter === "all" ? ids.slice(0, 100) : ids;
  }, [inGroup, filter]);
  const presence = usePresence(presenceIds).data;
  const has = useCallback((c: Col) => cols.includes(c), [cols]);
  const extra = useColumnExtras(accounts, has);
  const sortNow = useMemo(
    () => (sort.by === "order" || sort.by === "name" || has(sort.by) ? sort : { by: "order" as const, desc: false }),
    [sort, has],
  );
  const shown = useMemo(
    () =>
      sorted(
        matching.filter((a) => inFilter(a, filter, presence?.get(a.id))),
        sortNow,
        extra,
        accountName,
      ),
    [matching, filter, presence, sortNow, extra],
  );
  const filterCounts = useMemo(() => countByFilter(matching, presence), [matching, presence]);
  const { checked, checkedIds, mainSkipped, shownChecked, allShown, selectAll, toggleAll, tickRow, clear, reset } =
    useAccountTicks(accounts, shown);
  const canPlay = (id: number) => byId.get(id)?.status === "valid" && !live.has(id);
  const current = (selected !== null && byId.get(selected)) || shown[0] || null;
  const openId = narrow && !sheet ? undefined : current?.id;
  const needsSignIn = useMemo(() => accounts.filter((a) => a.status === "invalid").length, [accounts]);
  const again = useMemo(() => accounts.filter(canSignInAgain).map((a) => a.id), [accounts]);
  const lastChecked = useMemo(() => Math.max(0, ...accounts.map((a) => a.statusCheckedAt ?? 0)) || null, [accounts]);
  const activeGroup = group === null ? null : (groupById.get(group) ?? null);
  const emptyText =
    activeGroup && accounts.length && !inGroup.length
      ? t("accounts.groupEmpty", { name: activeGroup.name })
      : t("accounts.noMatch");

  const { checking, isChecking, runValidate } = useValidateAccounts(accounts);
  const befriend = useBefriend(checkedIds, byId);
  const signOut = useSignOutOthers(vaultMode);

  const removing = useRemoveAccounts(accounts, (ids) => {
    const keep = (a: AccountSummary) => !ids.includes(a.id);
    const last = shown.length - 1 - [...shown].reverse().findIndex((a) => !keep(a));
    const next = shown.slice(last + 1).find(keep) ?? shown.slice(0, last).reverse().find(keep);
    refocus.current = next?.id ?? null;
    reset();
  });

  const refocus = useRef<number | null | undefined>(undefined);
  useEffect(() => {
    if (refocus.current === undefined || removing.open) return;
    const id = refocus.current;
    refocus.current = undefined;
    const to =
      (id !== null && document.querySelector<HTMLElement>(`[data-name="${id}"]`)) ||
      document.getElementById("account-filter") ||
      document.querySelector<HTMLElement>("[data-rest]");
    to?.focus();
  }, [removing.open, accounts]);

  const shownCount = shown.length;
  const filterKey = `${q}\n${filter}\n${group}`;
  const lastFilter = useRef(filterKey);
  useEffect(() => {
    if (lastFilter.current === filterKey) return;
    lastFilter.current = filterKey;
    const timer = setTimeout(() => announce(shownCount ? t("accounts.shown", { count: shownCount }) : emptyText), 600);
    return () => clearTimeout(timer);
  }, [filterKey]);

  const open = (id: number) => {
    setSelected(id);
    if (narrow) setSheet(true);
  };
  const closeSheet = () => {
    const id = current?.id;
    setSheet(false);
    requestAnimationFrame(() =>
      document.querySelector<HTMLElement>(`[data-name="${id}"]`)?.focus({ preventScroll: true }),
    );
  };
  useEffect(() => {
    if (sheet) sheetRef.current?.focus({ preventScroll: true });
  }, [sheet]);

  useAccountShortcuts({
    selectAll,
    runValidate,
    checkedIds,
    openId,
    askRemove: removing.ask,
    sheet,
    closeSheet,
    clear,
  });

  async function addToGroup(g: Group) {
    const targets = checkedIds.flatMap((id) => byId.get(id) ?? []).filter((a) => !a.groupIds.includes(g.id));
    try {
      for (const a of targets) await update.mutateAsync({ id: a.id, patch: { groupIds: [...a.groupIds, g.id] } });
      toast(t("accounts.toast.addedToGroup", { count: checkedIds.length, group: g.name }));
    } catch {}
  }

  const cellsOf = useCallback(
    (a: AccountSummary) => cols.map((c) => colText(c, a, extra, now)).join("\t"),
    [cols, extra, now],
  );
  const clearFilters = () => {
    setQ("");
    setFilter("all");
    setGroup(null);
  };

  const panel = current && (
    <AnimatePresence mode="popLayout">
      <motion.div
        key={current.id}
        className="flex-1 min-h-0 flex flex-col"
        initial={{ opacity: 0 }}
        animate={{ opacity: 1, transition: TWEEN.fade }}
        exit={{ opacity: 0, transition: TWEEN.exit }}
      >
        <DetailPanel
          account={current}
          groups={groups}
          vaultMode={vaultMode}
          clipboardSeconds={clipboardSeconds}
          checking={isChecking(current.id)}
          instance={live.get(current.id)}
          tab={tab}
          onTab={setTab}
          onValidate={() => runValidate([current.id])}
          onRemove={() => removing.ask([current.id])}
          onLaunch={() => onLaunch([current.id])}
          menuOpen={menu?.solo === true && menu.id === current.id}
          onMenu={(from) => {
            const r = from.getBoundingClientRect();
            setMenu({ id: current.id, x: r.left, y: r.bottom + 4, from, solo: true });
          }}
          onClose={narrow ? closeSheet : undefined}
        />
      </motion.div>
    </AnimatePresence>
  );
  const pin = () => current && setSelected(current.id);
  const away = (isRtl() ? -1 : 1) * (reduced ? 0 : 32);

  return (
    <>
      <main
        ref={main}
        className={`@container scroll flex-1 min-w-0 page pb-6 flex flex-col gap-4 ${compact ? "compact" : ""}`}
      >
        <header className="flex flex-wrap items-start gap-x-6 gap-y-3">
          <div className="min-w-0 pt-1">
            <h1 className="page-title">{t("accounts.title")}</h1>
            <p className="page-sub flex flex-wrap items-center gap-x-3 gap-y-1">
              <span>
                <Counted k="accounts.total" n={accounts.length} />
              </span>
              {needsSignIn > 0 && (
                <button
                  type="button"
                  className="status-pill acc-need"
                  aria-pressed={filter === "invalid"}
                  onClick={() => {
                    if (filter === "invalid") return setFilter("all");
                    clearFilters();
                    setFilter("invalid");
                  }}
                >
                  <span aria-hidden="true" className="status-mark" data-shape="diamond" />
                  <span className="text-fg">
                    <Counted k="accounts.toast.needSignIn" n={needsSignIn} />
                  </span>
                </button>
              )}
              {again.length > 0 && (
                <Button size="sm" icon="signin" onClick={() => signInAgain(again)}>
                  {t("accounts.again.all", { count: again.length })}
                </Button>
              )}
            </p>
          </div>
          <AccountsToolbar
            total={accounts.length}
            selected={checkedIds}
            groups={groups}
            playable={checkedIds.filter(canPlay).length}
            friendable={befriend.friendable}
            mainSkipped={mainSkipped}
            checking={checking !== undefined}
            befriending={befriend.pending}
            onCheckAll={() => runValidate()}
            onCheck={() => runValidate(checkedIds)}
            onExport={setExportIds}
            onAdd={onAdd}
            onPlay={() => onLaunch(checkedIds)}
            onBefriend={befriend.ask}
            onAddToGroup={addToGroup}
            onEdit={() => setEditing(true)}
            onRemove={() => removing.ask(checkedIds)}
            onClear={clear}
          />
        </header>

        {accounts.length === 0 ? (
          <>
            {groups.length > 0 && (
              <div className="flex flex-wrap items-center gap-2">
                <GroupChips groups={groups} accounts={accounts} active={activeGroup?.id ?? null} onPick={setGroup} />
              </div>
            )}
            <Empty onAdd={onAdd} />
          </>
        ) : (
          <div className="relative flex-1 min-h-0 flex flex-col gap-4">
            <div className="flex flex-wrap items-center gap-2" inert={(narrow && sheet) || undefined}>
              <AccountSearch q={q} setQ={setQ} />
              <StatusFilter filter={filter} setFilter={setFilter} counts={filterCounts} />
              <ColumnPicker cols={cols} setCols={setCols} />
              {sortNow.by !== "order" && (
                <button type="button" className="chip" onClick={() => setSort({ by: "order", desc: false })}>
                  <Icon name="x" size={12} />
                  {t("accounts.myOrder")}
                </button>
              )}
              <GroupChips groups={groups} accounts={accounts} active={activeGroup?.id ?? null} onPick={setGroup} />
            </div>

            <div className="flex-[1_1_240px] min-h-0 flex" inert={(narrow && sheet) || undefined}>
              <div className="panel flex-1 min-w-0 flex flex-col overflow-hidden">
                <AccountsTable
                  rows={shown}
                  ordered={ordered}
                  groupById={groupById}
                  presence={presence}
                  compact={compact}
                  now={now}
                  currentId={openId}
                  checked={checked}
                  all={allShown}
                  some={shownChecked > 0}
                  live={live}
                  isChecking={isChecking}
                  onTick={tickRow}
                  onTickAll={toggleAll}
                  onOpen={open}
                  onMenu={(id, x, y, from) => {
                    setSelected(id);
                    setMenu({ id, x, y, from });
                  }}
                  onLaunch={(id) => onLaunch([id])}
                  menuId={menu && !menu.solo ? menu.id : undefined}
                  onReorder={applyOrder}
                  emptyText={emptyText}
                  onClearFilters={clearFilters}
                  cols={cols}
                  cellsOf={cellsOf}
                  sort={sortNow}
                  onSort={(by) => setSort(nextSort(sortNow, by))}
                />
                <footer className="h-9 flex-none flex items-center gap-4 px-4 meta border-t border-line">
                  <span>
                    {lastChecked
                      ? t("accounts.footerChecked", { when: ago(lastChecked, now) })
                      : t("accounts.footerNotChecked")}
                  </span>
                  <span className="mono ms-auto">v{import.meta.env.APP_VERSION}</span>
                </footer>
              </div>
              {!narrow && current && (
                <>
                  <Divider panel={detail} side="right" label={t("accounts.detailsWidth")} />
                  <aside
                    aria-label={t("accounts.details")}
                    onFocusCapture={pin}
                    style={{ width: detail.width, maxWidth: "40cqw" }}
                    className="panel relative flex-none ms-3 overflow-hidden flex flex-col"
                  >
                    {panel}
                  </aside>
                </>
              )}
            </div>
            <AnimatePresence>
              {narrow && sheet && current && (
                <motion.aside
                  key="sheet"
                  ref={sheetRef}
                  tabIndex={-1}
                  aria-label={t("accounts.details")}
                  onFocusCapture={pin}
                  className="acc-sheet"
                  initial={{ opacity: 0, x: away }}
                  animate={{ opacity: 1, x: 0, transition: SPRING.gentle }}
                  exit={{ opacity: 0, x: away / 2, transition: TWEEN.exit }}
                >
                  {panel}
                </motion.aside>
              )}
            </AnimatePresence>
          </div>
        )}
      </main>

      <AccountMenu
        at={menu}
        account={menu ? byId.get(menu.id) : undefined}
        selection={checkedIds}
        byId={byId}
        live={live}
        canLaunch={canPlay}
        onClose={() => setMenu(null)}
        onLaunch={onLaunch}
        onValidate={runValidate}
        onSignOut={signOut.ask}
        onRemove={removing.ask}
      />
      {removing.dialogs}
      <BulkEditDialog
        accounts={editing ? checkedIds.flatMap((id) => byId.get(id) ?? []) : null}
        groups={groups}
        onClose={() => setEditing(false)}
      />
      {befriend.dialog}
      {signOut.dialog}
      <ExportCookies
        ids={exportIds}
        accounts={accounts}
        vaultMode={vaultMode}
        onClose={() => setExportIds(undefined)}
      />
    </>
  );
}
