import type { KeyboardEvent } from "react";
import { isRtl } from "../../../i18n";

export function tabKeys(e: KeyboardEvent<HTMLElement>) {
  const all = [...e.currentTarget.querySelectorAll<HTMLElement>("[role=tab]")];
  const at = all.indexOf(document.activeElement as HTMLElement);
  const fore = isRtl() ? -1 : 1;
  const next =
    at < 0
      ? null
      : e.key === "ArrowRight"
        ? at + fore
        : e.key === "ArrowLeft"
          ? at - fore
          : e.key === "Home"
            ? 0
            : e.key === "End"
              ? all.length - 1
              : null;
  if (next === null) return;
  e.preventDefault();
  const to = all[(next + all.length) % all.length];
  to.focus();
  to.click();
}
