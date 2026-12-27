import { useEffect, useState, type RefObject } from "react";
import { FIRST, lastBlock, rememberBlock, type By } from "./blocks";
import { lastOf } from "./lastOf";

const LINE_PX = 120;
const ABOVE_ALL_PX = 1_000_000;
const IO_ROUNDING_PX = 2;

export function useBlockInView({
  main,
  gliding,
  look,
  by,
  searching,
}: {
  main: RefObject<HTMLElement | null>;
  gliding: RefObject<boolean>;
  look: RefObject<() => void>;
  by: By;
  searching: boolean;
}) {
  const [at, setAt] = useState(lastBlock ?? FIRST[by]);
  useEffect(() => {
    const el = main.current;
    if (!el || searching) return;
    const list = () => [...el.querySelectorAll<HTMLElement>("[data-block]")];
    let marks = list();
    let nearLine: Set<Element> | undefined;
    const read = () => {
      if (gliding.current) return;
      const line = el.getBoundingClientRect().top + LINE_PX;
      if (!marks.every((m) => m.isConnected)) relist();
      const ended = el.scrollTop + el.clientHeight >= el.scrollHeight - 2;
      const reached = (m: HTMLElement) => (!nearLine || nearLine.has(m)) && m.getBoundingClientRect().top <= line;
      const key = ((ended ? marks.at(-1) : lastOf(marks, reached)) ?? marks[0])?.dataset.block;
      if (!key) return;
      rememberBlock(key);
      setAt(key);
    };
    look.current = read;
    let spy: IntersectionObserver | undefined;
    let height = -1;
    const watch = () => {
      if (el.clientHeight === height) return;
      height = el.clientHeight;
      spy?.disconnect();
      nearLine = undefined;
      spy = new IntersectionObserver(
        (entries) => {
          let moved = !nearLine;
          const seen = (nearLine ??= new Set());
          if (entries.some((e) => !e.target.isConnected)) relist();
          for (const e of entries) {
            if (e.isIntersecting === seen.has(e.target)) continue;
            moved = true;
            if (e.isIntersecting) seen.add(e.target);
            else seen.delete(e.target);
          }
          if (moved) read();
        },
        { root: el, rootMargin: `${ABOVE_ALL_PX}px 0px ${LINE_PX + IO_ROUNDING_PX - height}px 0px` },
      );
      for (const mark of marks) spy.observe(mark);
    };
    const relist = () => {
      marks = list();
      for (const mark of marks) spy?.observe(mark);
    };
    watch();
    read();
    const resized = new ResizeObserver(watch);
    resized.observe(el);
    el.addEventListener("scroll", read, { passive: true });
    return () => {
      el.removeEventListener("scroll", read);
      resized.disconnect();
      spy?.disconnect();
      look.current = () => {};
    };
  }, [main, gliding, look, by, searching]);
  return [at, setAt] as const;
}
