import { useEffect, type RefObject } from "react";
import { api, events } from "../../api";
import { t } from "../../i18n";
import { EMPTY_DRAFT, type Draft } from "../../features/launch/target";
import { overlayOpen } from "../../ui/a11y";
import { toast, toastError } from "../../ui/Toast";
import type { Request } from "../navigation";

export function useIncomingLinks(
  handlers: RefObject<{ route: (r: Request) => void; advanced: boolean }>,
  setDraft: (draft: Draft) => void,
) {
  useEffect(() => {
    const take = () =>
      void api.takePendingLink().then((target) => {
        if (target) handlers.current.route({ view: "launch", play: target });
      }, toastError);
    take();
    const un = events.onOpenLink(take);
    return () => void un.then((f) => f());
  }, []);

  useEffect(() => {
    const onPaste = (e: ClipboardEvent) => {
      if (overlayOpen()) return;
      if (
        e.target instanceof Element &&
        e.target.closest(
          "input:not([type=checkbox], [type=radio], [type=range], [type=button], [type=submit], [type=color]), textarea, select, [contenteditable]",
        )
      )
        return;
      const text = e.clipboardData?.getData("text/plain").trim();
      if (!text || text.length > 2048) return;
      e.preventDefault();
      api.targetParse(text).then((v) => {
        if (v.kind === "invalid") return toast(t("app.pasteNotLink"), "error");
        if (v.kind === "unsupported") return toast(v.reason, "error");
        if (v.kind === "target") return handlers.current.route({ view: "launch", play: v.target });
        if (!handlers.current.advanced) return toast(t("app.pasteNotLink"), "error");
        setDraft({ ...EMPTY_DRAFT, text, parsed: { text, value: v } });
        handlers.current.route({ view: "launch" });
      }, toastError);
    };
    document.addEventListener("paste", onPaste);
    return () => document.removeEventListener("paste", onPaste);
  }, []);
}
