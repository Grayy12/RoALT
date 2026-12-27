import { memo, type KeyboardEvent, type PointerEvent, type RefObject } from "react";
import type { AccountSummary, Group, Presence } from "../../../api";
import { groupColor } from "../../../data";
import { t } from "../../../i18n";
import { Icon } from "../../../ui/Icon";
import type { Col } from "../columns";
import { accountName, Avatar, MainBadge, StandingTag, Status } from "../shared";

export type RowActions = {
  open: (id: number) => void;
  tick: (id: number, range: boolean) => void;
  menu: (id: number, x: number, y: number, from: HTMLElement) => void;
  launch: (id: number) => void;
  favourite: (a: AccountSummary) => void;
  gripDown: (e: PointerEvent<HTMLButtonElement>, id: number) => void;
  gripMove: (e: PointerEvent) => void;
  gripEnd: (cancel: boolean) => void;
  gripKey: (e: KeyboardEvent, id: number) => void;
  rowKey: (e: KeyboardEvent, id: number) => void;
  focused: (id: number) => void;
};

export const AccountRow = memo(function AccountRow({
  index,
  tabbable,
  menuOpen,
  a,
  p,
  groupById,
  compact,
  checkedAgo,
  current,
  checked,
  checking,
  playable,
  swap,
  cols,
  cells,
  fixed,
  drag,
  drop,
  act,
}: {
  index: number | undefined;
  tabbable: boolean;
  menuOpen: boolean;
  a: AccountSummary;
  p: Presence | undefined;
  groupById: Map<number, Group>;
  compact: boolean;
  checkedAgo: string | undefined;
  current: boolean;
  checked: boolean;
  checking: boolean;
  playable: boolean;
  swap: boolean;
  cols: Col[];
  cells: string;
  fixed: boolean;
  drag: boolean;
  drop: "top" | "bottom" | undefined;
  act: RefObject<RowActions>;
}) {
  const name = accountName(a);
  const cls = ["row", drag && "acc-row-drag", drop && `acc-drop-${drop}`];
  const tab = tabbable ? 0 : -1;
  return (
    <tr
      data-id={a.id}
      data-selected={current || undefined}
      aria-current={current || undefined}
      aria-rowindex={index}
      className={cls.filter(Boolean).join(" ")}
      onClick={() => act.current.open(a.id)}
      onFocus={() => act.current.focused(a.id)}
      onKeyDown={(e) => act.current.rowKey(e, a.id)}
      onContextMenu={(e) => {
        e.preventDefault();
        act.current.menu(
          a.id,
          e.clientX,
          e.clientY,
          e.currentTarget.querySelector<HTMLElement>("[data-more]") ?? e.currentTarget,
        );
      }}
    >
      <td
        onClick={(e) => {
          e.stopPropagation();
          act.current.tick(a.id, e.shiftKey);
        }}
      >
        <span className="acc-pick">
          {fixed ? (
            <span aria-hidden="true" className="grip acc-pin" />
          ) : a.main ? (
            <span aria-hidden="true" className="grip acc-pin" data-tip={t("accounts.detail.mainHint")}>
              <Icon name="lock" size={12} />
            </span>
          ) : (
            <button
              type="button"
              className="grip"
              data-grip={a.id}
              tabIndex={tab}
              aria-label={t("accounts.reorder", { name })}
              onPointerDown={(e) => act.current.gripDown(e, a.id)}
              onPointerMove={(e) => act.current.gripMove(e)}
              onPointerUp={() => act.current.gripEnd(false)}
              onPointerCancel={() => act.current.gripEnd(true)}
              onKeyDown={(e) => act.current.gripKey(e, a.id)}
              onClick={(e) => e.stopPropagation()}
            >
              <Icon name="grip" size={14} />
            </button>
          )}
          <input
            type="checkbox"
            className="cb"
            tabIndex={tab}
            aria-label={t("accounts.select", { name })}
            checked={checked}
            onChange={(e) => act.current.tick(a.id, (e.nativeEvent as globalThis.MouseEvent).shiftKey)}
            onClick={(e) => e.stopPropagation()}
          />
        </span>
      </td>
      <td className="pe-3 max-w-0">
        <div className="flex items-center gap-2.5 min-w-0">
          <Avatar account={a} size={compact ? 22 : 28} />
          <div className={compact ? "flex items-baseline gap-2 min-w-0" : "flex flex-col min-w-0 leading-tight"}>
            <span className="flex items-center gap-1.5 min-w-0">
              <button type="button" className="linkbtn font-semibold truncate" data-name={a.id} tabIndex={tab}>
                {name}
              </button>
              {a.main && <MainBadge />}
            </span>
            <span className="acc-handle mono text-xs text-fg-3 truncate">@{a.username}</span>
            <span className="acc-inline-status min-w-0 text-xs">
              <span className="inline-flex items-center gap-1.5 min-w-0 max-w-full">
                <Status status={a.status} presence={p} checking={checking} swap={swap} />
                <StandingTag account={a} />
              </span>
            </span>
          </div>
        </div>
      </td>
      <td className="acc-c-status pe-3 max-w-0">
        <span className="flex items-center gap-2 min-w-0">
          <Status status={a.status} presence={p} checking={checking} detail={checkedAgo} swap={swap} />
          <StandingTag account={a} />
        </span>
      </td>
      <td className="acc-c-groups pe-3">
        <div className="flex flex-wrap gap-1">
          {a.groupIds
            .flatMap((gid) => groupById.get(gid) ?? [])
            .map((g) => (
              <span key={g.id} className="tag">
                <span aria-hidden="true" className="w-1.5 h-1.5 rounded-full" style={{ background: groupColor(g) }} />
                {g.name}
              </span>
            ))}
        </div>
      </td>
      {cells !== "" &&
        cells.split("\t").map((text, i) => (
          <td
            key={i}
            className="acc-c-extra pe-3 mono text-xs text-fg-2 whitespace-nowrap"
            data-private={cols[i] === "robux" || cols[i] === "rap" ? "" : undefined}
          >
            {text}
          </td>
        ))}
      <td className="pe-2">
        <span className="flex items-center justify-end gap-0.5">
          <button
            type="button"
            className="wc acc-star"
            tabIndex={tab}
            aria-label={t("accounts.favouriteName", { name })}
            aria-pressed={a.favourite}
            onClick={(e) => {
              e.stopPropagation();
              act.current.favourite(a);
            }}
          >
            <Icon name="star" size={14} fill={a.favourite} />
          </button>
          <button
            type="button"
            className="wc"
            data-more
            tabIndex={tab}
            aria-haspopup="menu"
            aria-expanded={menuOpen}
            aria-label={t("accounts.menu.actionsFor", { name })}
            data-tip={t("accounts.menu.actionsFor", { name })}
            onClick={(e) => {
              e.stopPropagation();
              const r = e.currentTarget.getBoundingClientRect();
              act.current.menu(a.id, r.left, r.bottom + 4, e.currentTarget);
            }}
          >
            <Icon name="dots" size={16} />
          </button>
          {playable ? (
            <button
              type="button"
              className="btn btn-xs btn-icon"
              tabIndex={tab}
              aria-label={t("accounts.playWith", { name })}
              data-tip={t("accounts.playWith", { name })}
              onClick={(e) => {
                e.stopPropagation();
                act.current.launch(a.id);
              }}
            >
              <Icon name="play" size={12} fill />
            </button>
          ) : (
            <span aria-hidden="true" className="w-7 flex-none" />
          )}
        </span>
      </td>
    </tr>
  );
});
