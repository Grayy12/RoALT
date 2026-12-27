import { useEffect, useRef } from "react";
import { overlayOpen } from "../../ui/a11y";
import { requestNavigation, SHORTCUT_VIEW, type Request, type View } from "../navigation";
import { focusIn } from "./focusIn";

const MAIN = ".stage main";

type KeyActions = {
  route: (r: Request, opts?: { focus?: string }) => void;
  openAdd: () => void;
  advanced: boolean;
  go: (view: View, opts?: { focus?: string }) => void;
  simplePlay: () => void;
  setPalette: (open: boolean) => void;
};

export function useShellKeys(actions: KeyActions) {
  const keyActions = useRef(actions);
  keyActions.current = actions;

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (overlayOpen()) return;
      const typing = e.target instanceof HTMLElement && e.target.matches("input, textarea, select, [contenteditable]");
      if (e.key === "?" && !typing && !e.ctrlKey && !e.altKey) {
        e.preventDefault();
        requestNavigation("settings", "shortcuts");
        return;
      }
      if (!(e.ctrlKey || e.metaKey) || e.altKey) return;
      const to = SHORTCUT_VIEW[e.code];
      if (to) {
        e.preventDefault();
        if (document.activeElement instanceof HTMLElement) document.activeElement.blur();
        keyActions.current.route({ view: to }, { focus: MAIN });
      } else if (e.code === "Digit9") {
        e.preventDefault();
        if (document.activeElement instanceof HTMLElement) document.activeElement.blur();
        requestNavigation("settings", "performance");
      } else if (e.code === "KeyN") {
        e.preventDefault();
        keyActions.current.openAdd();
      } else if (e.code === "KeyK") {
        e.preventDefault();
        keyActions.current.setPalette(true);
      } else if (e.code === "KeyF") {
        e.preventDefault();
        if (focusIn(".stage main [data-find], #settings-search, #account-filter")) return;
        if (keyActions.current.advanced) keyActions.current.go("accounts", { focus: "#account-filter" });
        else keyActions.current.simplePlay();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);
}
