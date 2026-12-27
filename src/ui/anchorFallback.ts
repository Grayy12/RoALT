import type { CSSProperties } from "react";
import { isRtl } from "../i18n";

// https://bugs.webkit.org/show_bug.cgi?id=317926
export const placedByScript = !CSS.supports("overlay", "auto");

export const ANCHOR_PROPERTY = placedByScript ? "--anchor" : "anchor-name";
export const anchorStyle = (name: string) =>
  (placedByScript ? { "--anchor": name } : { anchorName: name }) as CSSProperties;
export const anchoredTo = (name: string) =>
  (placedByScript ? { "--anchored-to": name } : { positionAnchor: name }) as CSSProperties;

const frames = new WeakMap<HTMLElement, number>();

export function followAnchor(popover: HTMLElement, anchorOf: () => HTMLElement | null) {
  cancelAnimationFrame(frames.get(popover) ?? 0);
  const follow = () => {
    if (!popover.matches(":popover-open")) return;
    const anchor = anchorOf();
    if (anchor?.getClientRects().length) place(popover, anchor.getBoundingClientRect());
    frames.set(popover, requestAnimationFrame(follow));
  };
  follow();
}

function place(popover: HTMLElement, anchor: DOMRect) {
  const [side, align] = (popover.dataset.placement ?? "below-center").split("-");
  const { offsetWidth: width, offsetHeight: height } = popover;
  const { clientWidth, clientHeight } = document.documentElement;
  const style = getComputedStyle(popover);
  const gap = parseFloat(style.marginTop);
  const inset = parseFloat(style.marginLeft);

  const tops = [anchor.bottom + gap, anchor.top - gap - height];
  if (side === "above") tops.reverse();
  const lefts = [anchor.left, anchor.right - width];
  if ((align === "end") !== isRtl()) lefts.reverse();
  const centre = anchor.left + (anchor.width - width) / 2;

  popover.style.top = `${firstFit(tops, height, clientHeight, gap) - gap}px`;
  popover.style.left = `${firstFit(align === "center" ? [centre] : lefts, width, clientWidth, inset) - inset}px`;
}

function firstFit(starts: number[], size: number, room: number, margin: number) {
  const last = room - size - margin;
  const start = starts.find((at) => at >= margin && at <= last) ?? starts[0];
  return Math.max(margin, Math.min(start, last));
}

const anchorNamed = (name: string) => document.querySelector<HTMLElement>(`[style*="--anchor: ${name};"]`);

export function installAnchorFallback() {
  document.addEventListener(
    "beforetoggle",
    (e) => {
      const popover = e.target as HTMLElement;
      const anchorName = () => popover.style.getPropertyValue("--anchored-to");
      if (e.newState !== "open" || !anchorName()) return;
      requestAnimationFrame(() => followAnchor(popover, () => anchorNamed(anchorName())));
    },
    true,
  );
}
