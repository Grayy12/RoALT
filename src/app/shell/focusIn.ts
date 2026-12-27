export function focusIn(selector: string) {
  const els = document.querySelectorAll<HTMLElement>(selector);
  const el = [...els].find((node) => node.getClientRects().length > 0);
  if (!el) return false;
  if (el.matches("main")) el.setAttribute("tabindex", "-1");
  el.focus({ preventScroll: true });
  if (el instanceof HTMLInputElement) el.select();
  return true;
}
