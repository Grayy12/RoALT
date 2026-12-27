import { useMetrics, useSystemUsage } from "../../../data";
import { t } from "../../../i18n";
import { Meter } from "../../../ui/Meter";
import { Num } from "../../../ui/motion";
import { mb, pct, whole } from "../../monitor/format";
import { CLIENT_WHY } from "../home/decisionText";

export function Usage({ id }: { id: string }) {
  const m = useMetrics().data?.find((x) => x.instanceId === id);
  const ram = useSystemUsage(true).data?.memTotalMb;
  const commit = m && t("dashboard.memCommit", { memory: mb(m.memoryMb), commit: mb(m.privateMb) });
  return (
    <div className="home-usage">
      <span className="home-mini">
        <span className="home-mini-label">{t("home.cpu")}</span>
        <Meter value={m?.cpuPct ?? null} label={t("home.cpu")} className="home-mini-bar" />
        <Num value={m?.cpuPct} format={pct} />
      </span>
      <span className="home-mini" data-tip={commit}>
        <span className="home-mini-label">{t("home.memory")}</span>
        <Meter
          value={m && ram ? m.memoryMb : null}
          max={ram || 1}
          label={commit ?? t("home.memory")}
          className="home-mini-bar"
        />
        <Num value={m?.memoryMb} format={mb} />
      </span>
      {m?.fps != null && (
        <span className="home-mini" data-tip={t("monitor.fpsHint")}>
          <span className="home-mini-label">{t("monitor.fps")}</span>
          <Num value={m.fps} format={whole} />
        </span>
      )}
      {m && m.fps === null && m.frameWhy && m.frameWhy !== "ok" && (
        <span className="home-mini min-w-0" data-tip={t("monitor.fpsHint")}>
          <span className="home-mini-label">{t("monitor.fps")}</span>
          <span className="truncate">{t(CLIENT_WHY[m.frameWhy])}</span>
        </span>
      )}
      {m?.fpsLow != null && (
        <span className="home-mini" data-tip={t("monitor.fpsLowHint")}>
          <span className="home-mini-label">{t("monitor.fpsLow")}</span>
          <Num value={m.fpsLow} format={whole} />
        </span>
      )}
    </div>
  );
}
