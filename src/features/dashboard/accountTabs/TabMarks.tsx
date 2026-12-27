import { AnimatePresence, motion } from "motion/react";
import type { Instance } from "../../../api";
import { t } from "../../../i18n";
import { SPRING, TWEEN } from "../../../ui/motion";
import { StatusDot } from "../../../ui/Status";
import { STATE_TONE, STATES } from "../../launch/Running";
import type { HomeTab } from "../homeLayout";

export function LaunchMark({ inst, status }: { inst: Pick<Instance, "state"> | undefined; status: HomeTab["status"] }) {
  if (status === "queued" || status === "launching")
    return (
      <StatusDot
        tone="neutral"
        label={status === "queued" ? t("dashboard.tabs.queued") : t("launch.launching")}
        pulse
      />
    );
  if (inst)
    return (
      <StatusDot
        tone={STATE_TONE[inst.state]}
        label={STATES[inst.state][0]}
        pulse={inst.state === "starting" || inst.state === "joining"}
      />
    );
  return status === "failed" ? <StatusDot tone="attention" label={t("dashboard.tabs.failed")} /> : null;
}

export function ReadyRing({ on, still }: { on: boolean; still?: boolean }) {
  const label = t("dashboard.tabs.ready");
  if (still)
    return on ? (
      <span className="home-ready" data-tip={label}>
        <span className="sr-only">{label}</span>
      </span>
    ) : null;
  return (
    <AnimatePresence initial={false}>
      {on && (
        <motion.span
          key="ready"
          className="home-ready"
          data-tip={label}
          initial={{ opacity: 0, scale: 0.5 }}
          animate={{ opacity: 1, scale: 1, transition: SPRING.snappy }}
          exit={{ opacity: 0, scale: 0.5, transition: TWEEN.exit }}
        >
          <span className="sr-only">{label}</span>
        </motion.span>
      )}
    </AnimatePresence>
  );
}
