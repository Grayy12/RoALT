import type { AccountSummary, Instance } from "../../../api";
import type { FpsSource } from "../../../bindings/FpsSource";
import type { GpuAdapter } from "../../../bindings/GpuAdapter";
import { t, type Key } from "../../../i18n";
import { gpuFact } from "../../performance/presets";
import { tunedTag, type Line } from "../home/decisionText";

type Tag = { label: string; tip?: string; tone?: "attention" | "busy" };

const capitalized = (s: string) => s.charAt(0).toLocaleUpperCase() + s.slice(1);

export const FPS_TIP: Record<Exclude<FpsSource, "global" | "roblox">, Key> = {
  explicit: "dashboard.launchFpsCap",
  own: "dashboard.accountFpsCap",
  profile: "dashboard.profileFpsCap",
  rule: "dashboard.ruleFpsCap",
  group: "dashboard.groupFpsCap",
  tuner: "dashboard.tunerFpsCap",
};

function tunerTag(i: Instance, cause: Line | null): Tag | null {
  const tag = tunedTag(i.tuned);
  if (!tag || !i.tuned) return null;
  if (i.tuned.level > 0)
    return {
      label: t(tag.key, tag.params),
      tip: cause ? t("tuner.tag.heldWhy", { why: t(cause.key, cause.params) }) : t("tuner.tag.heldHint"),
      tone: "busy",
    };
  return i.tuned.exempt === "held" || i.tuned.exempt === "fullQuality"
    ? null
    : { label: t(tag.key, tag.params), tip: t("tuner.exemptHint") };
}

export function tagsOf(
  i: Instance,
  a: AccountSummary | undefined,
  afkOn: boolean,
  adapters: GpuAdapter[] | undefined,
  cause: Line | null,
) {
  const on = i.appliedLimits;
  const own = on.boost ? { ...i.limits, cpuCap: null, eco: false, trimEveryMin: null } : i.limits;
  const tags: Tag[] = [];
  if (i.held) tags.push({ label: t("dashboard.held"), tip: t("dashboard.heldHint") });
  if (a?.fullQuality) tags.push({ label: t("accounts.detail.fullQuality"), tip: t("accounts.detail.fullQualityHint") });
  if (on.boost) tags.push({ label: t("dashboard.boosted"), tip: t("dashboard.boostedHint") });
  const tuner = tunerTag(i, cause);
  if (tuner) tags.push(tuner);
  if (i.throttled && on.cpuCap !== null)
    tags.push({ label: t("dashboard.throttled"), tip: t("dashboard.throttledHint"), tone: "attention" });
  if (own.cpuCap !== null) tags.push({ label: t("dashboard.cpuPct", { pct: on.cpuCap ?? own.cpuCap }) });
  if (own.eco) tags.push({ label: t("dashboard.efficiency") });
  if (own.trimEveryMin) tags.push({ label: capitalized(t("launch.limits.trimItem")) });
  if (own.affinity !== null) tags.push({ label: capitalized(t("launch.limits.coresItem")) });
  if (afkOn && !i.antiAfk) tags.push({ label: `${t("dashboard.antiAfk")} · ${t("common.off")}` });
  if (i.micro) tags.push({ label: t("dashboard.micro") });
  if (i.fpsInForce && i.fpsSource !== "global" && i.fpsSource !== "roblox")
    tags.push({ label: t("dashboard.fpsCap", { fps: i.fpsInForce }), tip: t(FPS_TIP[i.fpsSource]) });
  const gpu = gpuFact(i, adapters);
  if (gpu) tags.push({ label: gpu.label, tip: gpu.tip, tone: gpu.other ? "attention" : undefined });
  const inherited = [
    on.cpuCap !== null && own.cpuCap === null && !i.throttled && t("dashboard.cpuPct", { pct: on.cpuCap }),
    on.eco && !own.eco && t("dashboard.efficiency"),
    !!on.trimEveryMin && own.trimEveryMin === null && capitalized(t("launch.limits.trimItem")),
    on.affinity !== null && own.affinity === null && capitalized(t("launch.limits.coresItem")),
    i.fpsSource === "global" && !!i.fpsInForce && t("dashboard.fpsCap", { fps: i.fpsInForce }),
  ].filter((s): s is string => !!s);
  if (inherited.length)
    tags.push({
      label: t("dashboard.fromSettingsCount", { count: inherited.length }),
      tip: `${t("dashboard.fromSettings")}: ${inherited.join(" · ")}`,
    });
  return tags;
}
