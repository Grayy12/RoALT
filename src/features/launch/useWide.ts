import { useLayoutEffect, useState, type RefObject } from "react";

const WIDE = 880;

export function useWide(ref: RefObject<HTMLElement | null>) {
  const [wide, setWide] = useState(true);
  useLayoutEffect(() => {
    const el = ref.current!;
    const check = () => setWide(el.clientWidth >= WIDE);
    check();
    const ro = new ResizeObserver(check);
    ro.observe(el);
    return () => ro.disconnect();
  }, [ref]);
  return wide;
}
