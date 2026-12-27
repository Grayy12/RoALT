import { memo } from "react";
import { t } from "../../../i18n";
import { AREAS } from "../areas";
import { GOALS } from "../goals";
import type { By } from "./blocks";
import { Later } from "./Drawing";
import { PARTS, type Part } from "./parts";

export const Page = memo(function Page({ by }: { by: By }) {
  let n = 0;
  const later = (p: Part) => {
    const i = n++;
    return (
      <Later key={i} n={i} by={by} block={p.block}>
        {p.draw()}
      </Later>
    );
  };
  if (by === "goals")
    return GOALS.map((g, c) => (
      <section key={g.id} className="set-area" aria-labelledby={`set-goal-${g.id}`}>
        <header className="set-goal-head" data-block={`goal/${g.id}`}>
          <h2 id={`set-goal-${g.id}`} className="page-title">
            {t(g.title)}
          </h2>
          <p className="page-sub">{t(g.say)}</p>
        </header>
        {PARTS.goals[c].map(later)}
      </section>
    ));
  return AREAS.map((a, c) => (
    <section key={a.id} className="set-area" aria-labelledby={`set-area-${a.id}`}>
      <h2 id={`set-area-${a.id}`} className="page-title set-area-title" data-block={`${a.id}/0`}>
        {t(a.label)}
      </h2>
      {PARTS.areas[c].map(later)}
    </section>
  ));
});
