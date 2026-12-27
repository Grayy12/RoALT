import { useEffect, useLayoutEffect, useRef, useState, type RefObject } from "react";

const WINDOW_FROM = 30;
const OVERSCAN = 12;

export function useRowWindow(
  count: number,
  compact: boolean,
  scroller: RefObject<HTMLDivElement | null>,
  tbody: RefObject<HTMLTableSectionElement | null>,
) {
  const windowed = count > WINDOW_FROM;
  const rowH = useRef(compact ? 44 : 56);
  const [view, setView] = useState<{ top: number; height: number; rowH?: number }>(() => ({
    top: 0,
    height: innerHeight,
  }));
  const overscan = view.rowH === undefined ? 0 : OVERSCAN;
  const first = windowed ? Math.max(0, Math.floor(view.top / rowH.current) - overscan) : 0;
  const last = windowed ? Math.min(count, Math.ceil((view.top + view.height) / rowH.current) + overscan) : count;
  const firstRef = useRef(first);
  firstRef.current = first;
  useEffect(() => {
    const el = scroller.current;
    if (!el || !windowed) return;
    const read = () => {
      const r = tbody.current?.querySelector<HTMLElement>("tr[data-id]");
      if (r && r.offsetHeight) rowH.current = r.offsetHeight;
      const top = el.scrollTop;
      const height = el.clientHeight;
      const h = rowH.current;
      setView((v) =>
        v.rowH === h &&
        Math.floor(v.top / h) === Math.floor(top / h) &&
        Math.ceil((v.top + v.height) / h) === Math.ceil((top + height) / h)
          ? v
          : { top, height, rowH: h },
      );
    };
    read();
    el.addEventListener("scroll", read, { passive: true });
    const ro = new ResizeObserver(read);
    ro.observe(el);
    return () => {
      el.removeEventListener("scroll", read);
      ro.disconnect();
    };
  }, [windowed]);
  useLayoutEffect(() => {
    if (!windowed) return;
    const r = tbody.current?.querySelector<HTMLElement>("tr[data-id]");
    if (r && r.offsetHeight && r.offsetHeight !== rowH.current) {
      rowH.current = r.offsetHeight;
      const el = scroller.current;
      if (el) setView({ top: el.scrollTop, height: el.clientHeight, rowH: rowH.current });
    }
  }, [windowed, compact, count]);
  return { windowed, first, last, firstRef, rowH, setView };
}
