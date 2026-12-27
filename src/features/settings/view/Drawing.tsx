import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type ReactNode,
  type RefObject,
} from "react";
import { whenIdle } from "../../../ui/idle";
import { useDrawRest } from "../jump";
import type { By } from "./blocks";
import { lastOf } from "./lastOf";
import { PLACES, START } from "./parts";

const Drawn = createContext<Record<By, number> | null>(null);

export function Later({ n, by, block, children }: { n: number; by: By; block?: string; children: ReactNode }) {
  const drawn = useContext(Drawn);
  return !drawn || n < drawn[by] ? (
    children
  ) : (
    <section className="set-section" data-block={block} data-later={n} data-by={by} />
  );
}

export type Drawer = { count: number; drawTo: (n: number) => void; fill: () => void };

export function Drawing({
  by,
  from,
  main,
  searching,
  api,
  drew,
  children,
}: {
  by: By;
  from: number;
  main: RefObject<HTMLElement | null>;
  searching: boolean;
  api: RefObject<Drawer | null>;
  drew: RefObject<() => void>;
  children: ReactNode;
}) {
  const [drawn, setDrawn] = useState<Record<By, number>>(() => ({ ...START, [by]: from }));
  const count = drawn[by];
  const all = count >= PLACES[by].total;
  const drawTo = useCallback((n: number) => setDrawn((d) => (n > d[by] ? { ...d, [by]: n } : d)), [by]);
  const drawAll = useCallback(() => drawTo(Infinity), [drawTo]);
  useDrawRest(all ? null : drawAll);
  const later = () => [...(main.current?.querySelectorAll<HTMLElement>(`[data-later][data-by="${by}"]`) ?? [])];
  const filling = useRef(false);
  const fill = () => {
    const el = main.current;
    if (!el || all || searching) return;
    const top = el.getBoundingClientRect().top;
    const fromView = [...el.querySelectorAll<HTMLElement>(".set-area > .set-section:not([data-later])")].filter(
      (s) => s.getBoundingClientRect().bottom > top,
    );
    for (const s of fromView) s.style.contentVisibility = "visible";
    const near = el.getBoundingClientRect().bottom + el.clientHeight / 2;
    const last = lastOf(later(), (p) => p.getBoundingClientRect().top < near);
    for (const s of fromView) s.style.contentVisibility = "";
    if (!last) return;
    filling.current = true;
    drawTo(Number(last.dataset.later) + 1);
  };
  useLayoutEffect(() => {
    api.current = { count, drawTo, fill };
    drew.current();
    if (!filling.current) return;
    filling.current = false;
    fill();
  });
  useLayoutEffect(fill, [by, searching]);
  useEffect(() => {
    const el = main.current;
    if (!el || all || searching) return;
    const io = new IntersectionObserver(
      (entries) => {
        const seen = entries
          .filter((e) => e.isIntersecting && e.target.isConnected)
          .map((e) => Number((e.target as HTMLElement).dataset.later));
        if (seen.length) drawTo(Math.max(...seen) + 1);
      },
      { root: el, rootMargin: "0px 0px 200% 0px" },
    );
    for (const p of later()) io.observe(p);
    return () => io.disconnect();
  }, [by, all, searching]);
  useEffect(() => {
    if (all || searching) return;
    return whenIdle(() => drawTo(count + 1), 500);
  }, [count, by, all, searching, drawTo]);
  return <Drawn value={drawn}>{children}</Drawn>;
}
