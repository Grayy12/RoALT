import { useRef } from "react";
import { isRtl, t } from "../../../i18n";

export function SizeHandle({
  name,
  detailed,
  tab,
  onSize,
  onSizing,
}: {
  name: string;
  detailed: boolean;
  tab: number;
  onSize: (width: number | null) => void;
  onSizing: () => void;
}) {
  const from = useRef<{ x: number; y: number; w: number; moved?: boolean } | null>(null);
  const end = (e: { currentTarget: Element }) => {
    if (from.current?.moved) {
      onSizing();
      onSize(parseFloat(tile(e).style.flexBasis));
    }
    from.current = null;
  };
  const tile = (e: { currentTarget: Element }) => e.currentTarget.closest<HTMLElement>(".tile")!;
  const fit = (el: HTMLElement, w: number) =>
    Math.round(Math.max(detailed ? 260 : 160, Math.min(el.parentElement!.clientWidth, w)));
  return (
    <button
      type="button"
      className="size-handle"
      tabIndex={tab}
      aria-label={t("dashboard.resizeCard", { name })}
      data-tip={t("dashboard.resizeHint")}
      onPointerDown={(e) => {
        if (e.button !== 0) return;
        e.preventDefault();
        e.currentTarget.setPointerCapture(e.pointerId);
        from.current = { x: e.clientX, y: e.clientY, w: tile(e).getBoundingClientRect().width };
      }}
      onPointerMove={(e) => {
        const f = from.current;
        if (!f || (!f.moved && Math.hypot(e.clientX - f.x, e.clientY - f.y) < 4)) return;
        f.moved = true;
        onSizing();
        const el = tile(e);
        const [dx, dy] = [(e.clientX - f.x) * (isRtl() ? -1 : 1), ((e.clientY - f.y) * 16) / 9];
        const w = fit(el, f.w + (Math.abs(dx) > Math.abs(dy) ? dx : dy));
        el.style.flex = `0 1 ${w}px`;
        el.style.maxWidth = "none";
      }}
      onPointerUp={end}
      onPointerCancel={end}
      onDoubleClick={() => onSize(null)}
      onKeyDown={(e) => {
        const out = isRtl() ? -20 : 20;
        const step = ({ ArrowLeft: -out, ArrowDown: -20, ArrowRight: out, ArrowUp: 20 } as Record<string, number>)[
          e.key
        ];
        if (e.key === "Home") onSize(null);
        else if (step) onSize(fit(tile(e), tile(e).getBoundingClientRect().width + step));
        else return;
        e.preventDefault();
      }}
    >
      <svg
        viewBox="0 0 10 10"
        width="10"
        height="10"
        aria-hidden="true"
        fill="none"
        stroke="currentColor"
        strokeWidth="1.2"
        strokeLinecap="round"
      >
        <path d="M9 2 2 9M9 6 6 9" />
      </svg>
    </button>
  );
}
