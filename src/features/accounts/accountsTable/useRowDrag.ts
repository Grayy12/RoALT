import { useLayoutEffect, useRef, useState, type KeyboardEvent, type PointerEvent, type RefObject } from "react";
import type { AccountSummary } from "../../../api";
import { announce } from "../../../ui/a11y";
import { STAGGER } from "../../../ui/motion";
import { accountName } from "../shared";

export function useRowDrag({
  rows,
  ordered,
  fixed,
  tbody,
  firstRef,
  onReorder,
}: {
  rows: AccountSummary[];
  ordered: AccountSummary[];
  fixed: boolean;
  tbody: RefObject<HTMLTableSectionElement | null>;
  firstRef: RefObject<number>;
  onReorder: (ids: number[]) => void;
}) {
  const rowEls = () => [...(tbody.current?.rows ?? [])].filter((r) => r.dataset.id);
  const [drag, setDrag] = useState<{ id: number; over: number } | null>(null);
  const dragging = useRef<{ id: number; startY: number; row: HTMLElement; over: number } | null>(null);
  const flip = useRef<Map<number, number> | null>(null);

  function snapshot() {
    const m = new Map<number, number>();
    for (const r of rowEls()) m.set(Number(r.dataset.id), r.getBoundingClientRect().top);
    flip.current = m;
  }

  function dropAt(id: number, over: number) {
    const from = rows.findIndex((a) => a.id === id);
    if (fixed || from < 0 || over < 0 || over > rows.length || over === from || over === from + 1) return false;
    if (rows[from].main || (over === 0 && rows[0]?.main)) return false;
    const ids = ordered.map((a) => a.id).filter((x) => x !== id);
    const at = over < rows.length ? ids.indexOf(rows[over].id) : ids.indexOf(rows[rows.length - 1].id) + 1;
    ids.splice(at, 0, id);
    snapshot();
    onReorder(ids);
    return true;
  }

  useLayoutEffect(() => {
    const before = flip.current;
    const list = rowEls();
    if (!before || !list.length) return;
    flip.current = null;
    for (const r of list) {
      r.style.transition = "none";
      r.style.transform = "";
    }
    const deltas = list.map(
      (r) => (before.get(Number(r.dataset.id)) ?? r.getBoundingClientRect().top) - r.getBoundingClientRect().top,
    );
    if (deltas.filter((d) => Math.abs(d) >= 1).length <= STAGGER.listLimit) {
      list.forEach((r, i) => Math.abs(deltas[i]) >= 1 && (r.style.transform = `translateY(${deltas[i]}px)`));
    }
    void tbody.current?.offsetHeight;
    for (const r of list) {
      r.style.transition = "";
      r.style.transform = "";
    }
  }, [rows, drag]);

  function gripDown(e: PointerEvent<HTMLButtonElement>, id: number) {
    const row = e.currentTarget.closest("tr");
    if (e.button !== 0 || !row) return;
    e.preventDefault();
    e.currentTarget.setPointerCapture(e.pointerId);
    const from = rows.findIndex((a) => a.id === id);
    row.style.transition = "none";
    dragging.current = { id, startY: e.clientY, row, over: from };
    setDrag({ id, over: from });
  }

  function gripMove(e: PointerEvent) {
    const d = dragging.current;
    if (!d || !tbody.current) return;
    d.row.style.transform = `translateY(${e.clientY - d.startY}px)`;
    const list = rowEls();
    let over = firstRef.current + list.length;
    for (let i = 0; i < list.length; i++) {
      if (list[i] === d.row) continue;
      const r = list[i].getBoundingClientRect();
      if (e.clientY < r.top + r.height / 2) {
        over = firstRef.current + i;
        break;
      }
    }
    if (over !== d.over) {
      d.over = over;
      setDrag({ id: d.id, over });
    }
  }

  function gripEnd(cancel: boolean) {
    const d = dragging.current;
    if (!d) return;
    dragging.current = null;
    setDrag(null);
    if (cancel || !dropAt(d.id, d.over)) snapshot();
  }

  function gripKey(e: KeyboardEvent, id: number) {
    const dir = e.key === "ArrowUp" ? -1 : e.key === "ArrowDown" ? 1 : 0;
    if (!dir) return;
    e.preventDefault();
    const i = rows.findIndex((a) => a.id === id);
    if (dropAt(id, dir < 0 ? i - 1 : i + 2)) {
      announce(`${accountName(rows[i])}: ${i + 1 + dir} / ${rows.length}`);
      requestAnimationFrame(() => document.querySelector<HTMLElement>(`[data-grip="${id}"]`)?.focus());
    }
  }

  return { drag, gripDown, gripMove, gripEnd, gripKey };
}
