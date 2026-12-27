import { useEffect, useRef } from "react";
import { motion } from "motion/react";
import type { Instance } from "../../api";
import { t } from "../../i18n";
import { EASE_CSS, SPRING, TWEEN } from "../../ui/motion";
import { StatusPill } from "../../ui/Status";
import { STATE_TONE } from "../launch/Running";

export function LivePill({ running, beat }: { running: Instance[]; beat: number }) {
  const ref = useRef<HTMLSpanElement>(null);
  useEffect(() => {
    const mark = ref.current?.querySelector(".status-mark");
    if (!beat || !mark) return;
    const a = mark.animate([{ opacity: 1 }, { opacity: 0.35 }, { opacity: 1 }], {
      duration: 500,
      easing: EASE_CSS.out,
    });
    return () => a.cancel();
  }, [beat]);
  const worst = (["disconnected", "starting", "joining"] as const).find((s) => running.some((i) => i.state === s));
  const tone = STATE_TONE[worst ?? "inGame"];
  return (
    <motion.span
      ref={ref}
      initial={{ opacity: 0, scale: 0.96 }}
      animate={{ opacity: 1, scale: 1, transition: SPRING.snappy }}
      exit={{ opacity: 0, transition: TWEEN.exit }}
    >
      <StatusPill tone={tone} label={t("app.running", { count: running.length })} />
    </motion.span>
  );
}
