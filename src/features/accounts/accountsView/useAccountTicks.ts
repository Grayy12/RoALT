import { useMemo, useRef, useState } from "react";
import type { AccountSummary } from "../../../api";
import { useSettings } from "../../../data";
import { t } from "../../../i18n";
import { announce } from "../../../ui/a11y";

export function useAccountTicks(accounts: AccountSummary[], shown: AccountSummary[]) {
  const [checked, setChecked] = useState<Set<number>>(() => new Set());
  const [mainSkipped, setMainSkipped] = useState(false);
  const rangeFrom = useRef<number | null>(null);
  const checkedIds = useMemo(() => accounts.filter((a) => checked.has(a.id)).map((a) => a.id), [accounts, checked]);
  const mainAccount = useMemo(() => accounts.find((a) => a.main), [accounts]);
  if (mainSkipped && (checked.size === 0 || (mainAccount && checked.has(mainAccount.id)))) setMainSkipped(false);

  const protectMain = useSettings().data?.protectMain ?? true;
  const pickable = protectMain ? shown.filter((a) => !a.main) : shown;
  const shownChecked = pickable.filter((a) => checked.has(a.id)).length;
  const allShown = pickable.length > 0 && shownChecked === pickable.length;
  const skipsMain = pickable.length < shown.length;
  const setTicks = (next: Set<number>) => {
    setChecked(next);
    announce(t("accounts.selected", { count: accounts.filter((a) => next.has(a.id)).length }));
  };
  const selectAll = () => {
    setTicks(new Set([...checked, ...pickable.map((a) => a.id)]));
    if (skipsMain) setMainSkipped(true);
  };
  const toggleAll = () => {
    if (!allShown) return selectAll();
    const n = new Set(checked);
    for (const a of shown) n.delete(a.id);
    setTicks(n);
  };
  const tickRow = (id: number, range: boolean) => {
    const on = !checked.has(id);
    const [a, b] = [shown.findIndex((x) => x.id === rangeFrom.current), shown.findIndex((x) => x.id === id)];
    let ids = [id];
    if (range && a >= 0 && b >= 0) {
      const span = shown.slice(Math.min(a, b), Math.max(a, b) + 1);
      ids = span.filter((x) => x.id === id || !(protectMain && x.main)).map((x) => x.id);
      if (on && ids.length < span.length) setMainSkipped(true);
    }
    rangeFrom.current = id;
    setChecked((s) => {
      const n = new Set(s);
      for (const x of ids)
        if (on) n.add(x);
        else n.delete(x);
      return n;
    });
  };
  const clear = () => checked.size > 0 && setTicks(new Set());
  const reset = () => setChecked(new Set());
  return { checked, checkedIds, mainSkipped, shownChecked, allShown, selectAll, toggleAll, tickRow, clear, reset };
}
