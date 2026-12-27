import type { ReactNode } from "react";
import type { ClientMetrics, OwnUsage } from "../../api";
import { fmtNum, t } from "../../i18n";
import { Num } from "../../ui/motion";
import { mb, pct, rate, whole } from "./format";
import type { Series } from "./series";
import { Sparkline } from "./Sparkline";

function Figure({
  label,
  chart,
  tip,
  children,
}: {
  label: string;
  chart?: ReactNode;
  tip?: string;
  children: ReactNode;
}) {
  return (
    <div className="mon-cell" data-tip={tip}>
      <dt className="mon-label">{label}</dt>
      <dd className="mon-value">
        <bdi>{children}</bdi>
      </dd>
      {chart && <dd className="mon-chart">{chart}</dd>}
    </div>
  );
}

export function Summary({
  clients,
  list,
  totals,
  own,
}: {
  clients: number;
  list?: ClientMetrics[];
  totals: Series;
  own?: OwnUsage;
}) {
  const total = (f: (m: ClientMetrics) => number | null) =>
    list?.some((m) => f(m) !== null) ? list.reduce((n, m) => n + (f(m) ?? 0), 0) : null;
  return (
    <div className="panel mon-strip">
      <dl className="mon-grid">
        <Figure label={t("monitor.clients")}>
          <Num value={clients} format={whole} />
        </Figure>
        <Figure
          label={t("monitor.cpuAll")}
          chart={<Sparkline values={totals.cpu} floor={10} zero label={t("monitor.cpuAll")} format={pct} />}
        >
          <Num value={total((m) => m.cpuPct)} format={pct} />
        </Figure>
        <Figure
          label={t("monitor.memoryAll")}
          chart={<Sparkline values={totals.mem} floor={64} label={t("monitor.memoryAll")} format={mb} />}
        >
          <Num value={total((m) => m.memoryMb)} format={mb} />
        </Figure>
        <Figure label={t("monitor.commitAll")}>
          <Num value={total((m) => m.privateMb)} format={mb} />
        </Figure>
        <Figure label={t("monitor.gpuMemory")}>
          <Num value={total((m) => m.gpuMemMb)} format={mb} />
        </Figure>
        <Figure label={t("monitor.io")}>
          <Num
            value={total((m) => ((m.readBps ?? m.writeBps) === null ? null : (m.readBps ?? 0) + (m.writeBps ?? 0)))}
            format={rate}
          />
        </Figure>
        <Figure
          label={t("monitor.roalt")}
          tip={own && t("monitor.roaltHint", { cpu: pct(own.cpuPct), n: fmtNum(own.processes) })}
        >
          <Num value={own?.memoryMb} format={mb} />
        </Figure>
      </dl>
    </div>
  );
}
