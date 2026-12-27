import { useId } from "react";
import { motion } from "motion/react";
import type { ServerOrder } from "../../../api";
import { t, type Key } from "../../../i18n";
import { Icon } from "../../../ui/Icon";
import { lid, SPRING } from "../../../ui/motion";
import { MenuLabel, MenuRadioItem, MenuSeparator, Popover, useAnchor } from "../../../ui/Popover";

const ORDERS: { value: ServerOrder; label: Key }[] = [
  { value: "bestLatency", label: "servers.orderBestPing" },
  { value: "occupancyDesc", label: "servers.orderMostFull" },
  { value: "occupancyAsc", label: "servers.orderMostEmpty" },
  { value: "recommended", label: "servers.orderRecommended" },
];

export function Sorts({
  value,
  locked,
  reasonId,
  fastestFor,
  onPick,
}: {
  value: ServerOrder;
  locked: (o: ServerOrder) => boolean;
  reasonId: string;
  fastestFor: string | undefined;
  onPick: (o: ServerOrder) => void;
}) {
  const id = useId();
  const anchor = useAnchor();
  const menu = `${id}sorts`;
  const label = (o: (typeof ORDERS)[number]) =>
    o.value === "bestLatency" && fastestFor ? t("servers.orderFastestFor", { name: fastestFor }) : t(o.label);
  const current = ORDERS.find((o) => o.value === value)!;
  return (
    <>
      <div role="group" aria-label={t("servers.sortServers")} className="seg-group srv-sorts" data-thumb>
        {ORDERS.map((o) => {
          const on = o.value === value;
          const lock = locked(o.value);
          return (
            <button
              key={o.value}
              type="button"
              className="seg inline-flex items-center gap-1.5"
              data-choice
              aria-pressed={on}
              aria-disabled={lock || undefined}
              aria-describedby={lock ? reasonId : undefined}
              onClick={() => !on && onPick(o.value)}
            >
              {on && (
                <motion.span
                  layoutId={lid("srv-sort", id, "thumb")}
                  className="seg-thumb"
                  style={{ inset: 0, zIndex: -1, borderRadius: 999 }}
                  transition={SPRING.snappy}
                />
              )}
              {lock && <Icon name="lock" size={12} />}
              {label(o)}
            </button>
          );
        })}
      </div>
      <button type="button" className="btn btn-sm srv-sort-menu" popoverTarget={menu} style={anchor.style}>
        {t("servers.sortBy", { order: label(current) })}
        <Icon name="chevron" size={14} />
      </button>
      <Popover id={menu} anchor={anchor.name} role="menu" label={t("servers.sortServers")}>
        {ORDERS.map((o) => (
          <MenuRadioItem
            key={o.value}
            checked={o.value === value}
            disabled={locked(o.value)}
            onSelect={() => {
              onPick(o.value);
              document.getElementById(menu)?.hidePopover();
            }}
          >
            {label(o)}
          </MenuRadioItem>
        ))}
        {ORDERS.some((o) => locked(o.value)) && (
          <>
            <MenuSeparator />
            <MenuLabel>{t("servers.needAccountSort")}</MenuLabel>
          </>
        )}
      </Popover>
    </>
  );
}
