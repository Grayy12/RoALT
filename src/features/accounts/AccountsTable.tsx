import { useLayoutEffect, useRef, useState } from "react";
import { flushSync } from "react-dom";
import type { AccountSummary, Group, Instance, Presence } from "../../api";
import { useUpdateAccount } from "../../data";
import { t } from "../../i18n";
import { Button } from "../../ui/Button";
import { Icon } from "../../ui/Icon";
import { riseIn, STAGGER } from "../../ui/motion";
import { AccountRow, type RowActions } from "./accountsTable/AccountRow";
import { useRowDrag } from "./accountsTable/useRowDrag";
import { useRowWindow } from "./accountsTable/useRowWindow";
import { colLabel, type Col, type Sort } from "./columns";
import { ago } from "./shared";

export function AccountsTable({
  rows,
  ordered,
  groupById,
  presence,
  compact,
  now,
  currentId,
  checked,
  all,
  some,
  live,
  isChecking,
  onTick,
  onTickAll,
  onOpen,
  onMenu,
  onLaunch,
  menuId,
  onReorder,
  emptyText,
  onClearFilters,
  cols,
  cellsOf,
  sort,
  onSort,
}: {
  rows: AccountSummary[];
  ordered: AccountSummary[];
  groupById: Map<number, Group>;
  presence: Map<number, Presence> | undefined;
  compact: boolean;
  now: number;
  currentId: number | undefined;
  checked: Set<number>;
  all: boolean;
  some: boolean;
  live: Map<number, Instance>;
  isChecking: (id: number) => boolean;
  onTick: (id: number, range: boolean) => void;
  onTickAll: () => void;
  onOpen: (id: number) => void;
  onMenu: (id: number, x: number, y: number, from: HTMLElement) => void;
  onLaunch: (id: number) => void;
  menuId?: number;
  onReorder: (ids: number[]) => void;
  emptyText: string;
  onClearFilters: () => void;
  cols: Col[];
  cellsOf: (a: AccountSummary) => string;
  sort: Sort;
  onSort: (by: "name" | Col) => void;
}) {
  const update = useUpdateAccount();
  const fixed = sort.by !== "order";
  const sortHead = (by: "name" | Col, label: string, className?: string) => (
    <th
      key={by}
      className={className}
      aria-sort={sort.by === by ? (sort.desc ? "descending" : "ascending") : undefined}
    >
      <button type="button" className="acc-sort" onClick={() => onSort(by)}>
        {label}
        {sort.by === by && <Icon name="chevron" size={12} className={sort.desc ? "" : "rotate-180"} />}
      </button>
    </th>
  );
  const scroller = useRef<HTMLDivElement>(null);
  const tbody = useRef<HTMLTableSectionElement>(null);
  const { windowed, first, last, firstRef, rowH, setView } = useRowWindow(rows.length, compact, scroller, tbody);

  const [focusId, setFocusId] = useState<number | null>(null);
  const shownSlice = rows.slice(first, last);
  const tabId =
    [focusId, currentId].find((id) => id != null && shownSlice.some((a) => a.id === id)) ?? shownSlice[0]?.id;

  function focusName(i: number) {
    const a = rows[i];
    if (!a) return;
    setFocusId(a.id);
    const el = document.querySelector<HTMLElement>(`[data-name="${a.id}"]`);
    if (el) return el.focus();
    const s = scroller.current;
    if (!s) return;
    s.scrollTop = Math.max(0, i * rowH.current - s.clientHeight / 2);
    flushSync(() => setView({ top: s.scrollTop, height: s.clientHeight, rowH: rowH.current }));
    document.querySelector<HTMLElement>(`[data-name="${a.id}"]`)?.focus();
  }
  const { drag, gripDown, gripMove, gripEnd, gripKey } = useRowDrag({
    rows,
    ordered,
    fixed,
    tbody,
    firstRef,
    onReorder,
  });
  const seen = useRef(new Set<number>());

  useLayoutEffect(() => {
    const fresh = rows.filter((a) => !seen.current.has(a.id));
    seen.current = new Set(rows.map((a) => a.id));
    if (fresh.length > STAGGER.listLimit) return;
    fresh.forEach((a, i) => {
      const r = tbody.current?.querySelector<HTMLElement>(`tr[data-id="${a.id}"]`);
      if (r) riseIn(r, i);
    });
  }, [rows]);

  const act = useRef<RowActions>(null!);
  act.current = {
    open: onOpen,
    tick: onTick,
    menu: onMenu,
    launch: onLaunch,
    favourite: (a) => update.mutate({ id: a.id, patch: { favourite: !a.favourite } }),
    gripDown,
    gripMove,
    gripEnd,
    gripKey,
    rowKey: (e, id) => {
      const dir = e.key === "ArrowUp" ? -1 : e.key === "ArrowDown" ? 1 : 0;
      if (!dir || e.defaultPrevented || e.altKey || e.ctrlKey || e.metaKey) return;
      e.preventDefault();
      focusName(rows.findIndex((a) => a.id === id) + dir);
    },
    focused: setFocusId,
  };

  const from = drag ? rows.findIndex((a) => a.id === drag.id) : -1;
  const dropLine = drag && drag.over !== from && drag.over !== from + 1 ? drag.over : -1;
  const swap = rows.length <= STAGGER.listLimit;

  return (
    <div ref={scroller} className="acc-table scroll flex-1 min-h-0">
      <table
        className="w-full border-separate border-spacing-0"
        aria-label={t("accounts.title")}
        aria-rowcount={windowed ? rows.length + 1 : undefined}
      >
        <thead>
          <tr>
            <th
              className="acc-c-pick"
              onClick={(e) =>
                e.target === e.currentTarget || (e.target as Element).matches(".acc-pick") ? onTickAll() : undefined
              }
            >
              <span className="acc-pick">
                <span aria-hidden="true" className="w-[18px] flex-none" />
                <input
                  type="checkbox"
                  className="cb"
                  aria-label={t("accounts.selectAll")}
                  checked={all}
                  ref={(el) => {
                    if (el) el.indeterminate = some && !all;
                  }}
                  onChange={onTickAll}
                />
              </span>
            </th>
            {sortHead("name", t("accounts.colAccount"))}
            <th className="acc-c-status">{t("accounts.colStatus")}</th>
            <th className="acc-c-groups">{t("accounts.groups.title")}</th>
            {cols.map((c) => sortHead(c, colLabel(c), "acc-c-extra"))}
            <th className="acc-c-act">
              <span className="sr-only">{t("launch.running.actions")}</span>
            </th>
          </tr>
        </thead>
        <tbody ref={tbody}>
          {first > 0 && <Spacer height={first * rowH.current} span={5 + cols.length} />}
          {shownSlice.map((a, j) => (
            <AccountRow
              key={a.id}
              index={windowed ? first + j + 2 : undefined}
              tabbable={tabId === a.id}
              menuOpen={menuId === a.id}
              a={a}
              p={presence?.get(a.id)}
              groupById={groupById}
              compact={compact}
              checkedAgo={!compact && a.statusCheckedAt ? ago(a.statusCheckedAt, now) : undefined}
              current={currentId === a.id}
              checked={checked.has(a.id)}
              checking={isChecking(a.id)}
              playable={a.status === "valid" && !live.has(a.id)}
              swap={swap}
              cols={cols}
              cells={cellsOf(a)}
              fixed={fixed}
              drag={drag?.id === a.id}
              drop={
                dropLine === first + j
                  ? "top"
                  : dropLine === rows.length && first + j === rows.length - 1
                    ? "bottom"
                    : undefined
              }
              act={act}
            />
          ))}
          {last < rows.length && <Spacer height={(rows.length - last) * rowH.current} span={5 + cols.length} />}
        </tbody>
      </table>
      {rows.length === 0 && (
        <div className="empty enter m-4">
          {emptyText}
          <Button size="md" onClick={onClearFilters}>
            {t("accounts.clearFilters")}
          </Button>
        </div>
      )}
    </div>
  );
}

const Spacer = ({ height, span }: { height: number; span: number }) => (
  <tr aria-hidden="true">
    <td colSpan={span} className="p-0" style={{ height }} />
  </tr>
);
