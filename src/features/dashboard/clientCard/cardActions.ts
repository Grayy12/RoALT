import type { KeyboardEvent, MouseEvent } from "react";
import type { Instance } from "../../../api";
import type { MenuAt } from "../ClientMenu";
import type { useGridDrag } from "../useGridDrag";

export type GripProps = ReturnType<ReturnType<typeof useGridDrag>["grip"]>;
export type CardActions = {
  size: (accountId: number, width: number | null) => void;
  sizing: () => void;
  menu: (at: MenuAt) => void;
  pick: (id: string, range: boolean) => void;
  grip: (id: string) => GripProps;
};

export function cardKeys(
  i: Instance,
  hidden: boolean,
  menu: (at: MenuAt) => void,
  show: () => unknown,
  pick?: (range: boolean) => void,
) {
  return {
    onKeyDown: (e: KeyboardEvent<HTMLElement>) => {
      if (e.target !== e.currentTarget) return;
      if (e.key === "Enter") void show();
      if (pick && e.key === " ") {
        e.preventDefault();
        pick(e.shiftKey);
      }
      if (e.key === "ContextMenu" || (e.shiftKey && e.key === "F10")) {
        e.preventDefault();
        const r = e.currentTarget.getBoundingClientRect();
        menu({ inst: i, hidden, x: r.left + 12, y: r.top + 12, from: e.currentTarget });
      }
    },
    onContextMenu: (e: MouseEvent<HTMLElement>) => {
      e.preventDefault();
      menu({ inst: i, hidden, x: e.clientX, y: e.clientY, from: e.currentTarget });
    },
  };
}
