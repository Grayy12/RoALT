import { t } from "../../i18n";
import { KEEP } from "./series";

export function Sparkline({
  values = [],
  floor,
  zero,
  label,
  format,
}: {
  values?: number[];
  floor: number;
  zero?: boolean;
  label: string;
  format: (n: number) => string;
}) {
  const baseline = (
    <line className="mon-spark-base" x1={0} y1={23.5} x2={100} y2={23.5} vectorEffect="non-scaling-stroke" />
  );
  if (values.length < 2)
    return (
      <svg className="mon-spark" viewBox="0 0 100 24" preserveAspectRatio="none" aria-hidden="true">
        {baseline}
      </svg>
    );
  const lo = Math.min(...values);
  const hi = Math.max(...values);
  const base = zero ? 0 : lo;
  const span = Math.max(floor, hi - base);
  const x = (i: number) => (((i + KEEP - values.length) / (KEEP - 1)) * 100).toFixed(2);
  const y = (v: number) => (22 - ((v - base) / span) * 20).toFixed(2);
  const pts = values.map((v, i) => `${x(i)},${y(v)}`);
  const range = t("monitor.range", { label, min: format(lo), max: format(hi), now: format(values[values.length - 1]) });
  return (
    <svg
      className="mon-spark"
      viewBox="0 0 100 24"
      preserveAspectRatio="none"
      role="img"
      aria-label={range}
      data-tip={range}
    >
      {baseline}
      <path className="mon-spark-area" d={`M${x(0)},24L${pts.join("L")}L100,24Z`} />
      <polyline className="mon-spark-line" points={pts.join(" ")} vectorEffect="non-scaling-stroke" />
    </svg>
  );
}
