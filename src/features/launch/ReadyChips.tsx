import { AnimatePresence, motion } from "motion/react";
import { Collapse, SPRING, TWEEN } from "../../ui/motion";

export type Chip = { key: string; text: string; edit?: string };

export function ReadyChips({ chips, onEdit }: { chips: Chip[]; onEdit: (selector: string) => void }) {
  return (
    <Collapse open={chips.length > 0}>
      <div className="play-chips">
        <AnimatePresence mode="popLayout" initial={false}>
          {chips.map((c) => (
            <motion.span
              key={c.key}
              layout="position"
              className="inline-flex max-w-full"
              initial={{ opacity: 0, scale: 0.9 }}
              animate={{ opacity: 1, scale: 1 }}
              exit={{ opacity: 0, scale: 0.9, transition: TWEEN.exit }}
              transition={SPRING.snappy}
            >
              {c.edit ? (
                <button type="button" className="chip chip-sm max-w-full" onClick={() => onEdit(c.edit!)}>
                  <span className="truncate">{c.text}</span>
                </button>
              ) : (
                <span className="tag max-w-full min-h-[var(--h-sm)] px-2.5">
                  <span className="truncate">{c.text}</span>
                </span>
              )}
            </motion.span>
          ))}
        </AnimatePresence>
      </div>
    </Collapse>
  );
}
