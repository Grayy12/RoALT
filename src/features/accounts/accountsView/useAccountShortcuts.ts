import { useEffect, useRef } from "react";
import { overlayOpen } from "../../../ui/a11y";

const isTyping = (el: EventTarget | null) =>
  el instanceof HTMLElement &&
  (el.matches("textarea, select, input:not([type=checkbox]):not([type=radio])") || el.isContentEditable);

type ShortcutActions = {
  selectAll: () => void;
  runValidate: (ids?: number[]) => void;
  checkedIds: number[];
  openId: number | undefined;
  askRemove: (ids: number[]) => void;
  sheet: boolean;
  closeSheet: () => void;
  clear: () => void;
};

export function useAccountShortcuts(actions: ShortcutActions) {
  const keyRef = useRef(actions);
  keyRef.current = actions;

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.defaultPrevented || overlayOpen()) return;
      const typing = isTyping(e.target);
      const ctrl = e.ctrlKey || e.metaKey;
      const k = e.key.toLowerCase();
      const cur = keyRef.current;
      if (ctrl && k === "a" && !typing) {
        e.preventDefault();
        cur.selectAll();
      } else if (ctrl && k === "r") {
        e.preventDefault();
        cur.runValidate(cur.checkedIds.length ? cur.checkedIds : undefined);
      } else if (e.key === "Delete" && !typing) {
        const row = e.target instanceof Element ? e.target.closest<HTMLElement>("tr[data-id]") : null;
        const ids = cur.checkedIds.length
          ? cur.checkedIds
          : row
            ? [Number(row.dataset.id)]
            : cur.openId !== undefined
              ? [cur.openId]
              : [];
        if (ids.length) cur.askRemove(ids);
      } else if (e.key === "Escape" && !typing) {
        if (cur.sheet) cur.closeSheet();
        else cur.clear();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);
}
