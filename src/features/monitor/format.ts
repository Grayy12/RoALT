import { fmtNum, t } from "../../i18n";

export const NONE = "—";
export const one = (n: number) => fmtNum(n, { minimumFractionDigits: 1, maximumFractionDigits: 1 });
export const whole = (n: number) => fmtNum(Math.round(n));
export const mb = (n: number) => (n >= 1024 ? t("monitor.gb", { n: one(n / 1024) }) : t("monitor.mb", { n: whole(n) }));
export const mbOr = (n: number | null) => (n === null ? NONE : mb(n));
export const pct = (n: number | null) => (n === null ? NONE : t("settings.percent", { n: n < 10 ? one(n) : whole(n) }));
export function rate(bps: number | null) {
  if (bps === null) return NONE;
  if (bps >= 1024 * 1024) return t("monitor.mbps", { n: one(bps / 1024 / 1024) });
  if (bps >= 1024) return t("monitor.kbps", { n: whole(bps / 1024) });
  return t("monitor.bps", { n: whole(bps) });
}
