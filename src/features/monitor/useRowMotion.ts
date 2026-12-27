import { useLayoutEffect, useRef, type RefObject } from "react";
import { DUR, EASE_CSS, prefersReducedMotion, riseIn, STAGGER } from "../../ui/motion";

export function useRowMotion(body: RefObject<HTMLTableSectionElement | null>, ids: string[]) {
  const tops = useRef<Map<string, number> | null>(null);
  const key = ids.join(" ");
  useLayoutEffect(() => {
    const rows = [...(body.current?.rows ?? [])];
    const before = tops.current;
    tops.current = new Map(rows.map((r) => [r.dataset.id!, r.offsetTop]));
    if (!before || rows.length > STAGGER.listLimit) return;
    let fresh = 0;
    for (const r of rows) {
      const was = before.get(r.dataset.id!);
      if (was === undefined) riseIn(r, fresh++);
      else if (was !== r.offsetTop && !prefersReducedMotion()) {
        r.getAnimations().forEach((a) => a.cancel());
        r.animate([{ translate: `0 ${was - r.offsetTop}px` }, { translate: "0 0" }], {
          duration: DUR.move + 80,
          easing: EASE_CSS.out,
        });
      }
    }
  }, [key, body]);
}
