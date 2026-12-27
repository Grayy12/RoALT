import { useLayoutEffect, useRef, useState, type FocusEvent } from "react";
import type { AccountSummary, ClientMetrics, Instance } from "../../api";
import { useGpuAdapters } from "../../data";
import { fmtNum, t, type Key } from "../../i18n";
import { Skeleton } from "../../ui/Bits";
import { Button } from "../../ui/Button";
import { Icon } from "../../ui/Icon";
import { StatusPill } from "../../ui/Status";
import { Avatar } from "../accounts/shared";
import { tunedTag } from "../dashboard/home/decisionText";
import { STATE_TONE, STATES, uptime, useNow } from "../launch/Running";
import { gpuFact } from "../performance/presets";
import { keepOrder, nextSort, sortRows, type Col, type Sort } from "./clientSort";
import { mb, mbOr, pct, rate, whole } from "./format";
import { nameOf } from "./nameOf";
import type { Series } from "./series";
import { Sparkline } from "./Sparkline";
import { useRowMotion } from "./useRowMotion";

let lastSort: Sort = null;

export function ClientTable({
  running,
  byInst,
  hist,
  accounts,
  onLimits,
}: {
  running: Instance[];
  byInst: Map<string, ClientMetrics>;
  hist: ReadonlyMap<string, Series>;
  accounts: Map<number, AccountSummary>;
  onLimits: (id: string) => void;
}) {
  const now = useNow(30_000);
  const adapters = useGpuAdapters().data;
  const [sort, setSort] = useState(lastSort);
  const [frozen, setFrozen] = useState<string[] | null>(null);
  const inside = useRef({ pointer: false, focus: false });
  const shown = useRef<string[]>([]);
  const body = useRef<HTMLTableSectionElement>(null);
  const box = useRef<HTMLDivElement>(null);

  const sorted = sortRows(running, sort, byInst);
  const rows = frozen ? keepOrder(sorted, frozen) : sorted;
  const ids = rows.map((i) => i.id);
  useLayoutEffect(() => {
    shown.current = ids;
  });
  useRowMotion(body, ids);

  const clearSticky = (e: FocusEvent<HTMLTableSectionElement>) => {
    const el = e.target as HTMLElement;
    if (!el.matches(":focus-visible")) return;
    const r = el.getBoundingClientRect();
    const [lo, hi] = [...e.currentTarget.querySelectorAll(".mon-acc, .mon-act")]
      .map((c) => c.getBoundingClientRect())
      .sort((a, b) => a.left - b.left);
    const dx = r.left < lo.right + 4 ? r.left - lo.right - 4 : r.right > hi.left - 4 ? r.right - hi.left + 4 : 0;
    if (dx) box.current!.scrollBy({ left: dx, behavior: "instant" });
  };

  const hold = (where: "pointer" | "focus", on: boolean) => {
    inside.current[where] = on;
    const held = inside.current.pointer || inside.current.focus;
    setFrozen((f) => (held ? (f ?? shown.current) : null));
  };
  const sortBy = (col: Col) => {
    const next = nextSort(sort, col);
    lastSort = next;
    setSort(next);
    setFrozen((f) => f && sortRows(running, next, byInst).map((i) => i.id));
  };
  const head = (col: Col, label: Key, hint?: Key) => {
    const dir = sort?.col === col ? sort.dir : undefined;
    const tip = hint ? t(hint) : undefined;
    return (
      <th scope="col" className="mon-num" aria-sort={dir && (dir === "desc" ? "descending" : "ascending")}>
        <button
          type="button"
          className="mon-sort"
          data-dir={dir}
          data-tip={tip}
          aria-description={tip}
          onClick={() => sortBy(col)}
        >
          <Icon name="chevron" size={12} className="mon-sort-mark" />
          {t(label)}
        </button>
      </th>
    );
  };
  const cell = (text: string | undefined) =>
    text === undefined ? <Skeleton width={36} height={10} className="ms-auto" /> : <bdi>{text}</bdi>;

  return (
    <div ref={box} className="scroll mon-scroll">
      <table className="mon-table">
        <thead onFocus={clearSticky}>
          <tr>
            <th scope="col" className="mon-acc">
              {t("monitor.account")}
            </th>
            <th scope="col">{t("monitor.state")}</th>
            {head("cpu", "monitor.cpu")}
            <th scope="col" className="mon-trend">
              <span className="sr-only">{t("monitor.cpuTrend")}</span>
            </th>
            {head("memory", "monitor.memory", "monitor.memoryHint")}
            <th scope="col" className="mon-trend">
              <span className="sr-only">{t("monitor.memoryTrend")}</span>
            </th>
            {head("commit", "monitor.commitCol", "monitor.commitHint")}
            {head("gpu", "monitor.gpu", "monitor.gpuHint")}
            {head("gpuMem", "monitor.gpuMem", "monitor.gpuMemoryHint")}
            {head("fps", "monitor.fps", "monitor.fpsHint")}
            {head("fpsLow", "monitor.fpsLow", "monitor.fpsLowHint")}
            {head("read", "monitor.read")}
            {head("write", "monitor.write")}
            {head("up", "monitor.up")}
            {head("restarts", "monitor.restarts", "monitor.restartsHint")}
            <th scope="col" className="mon-act">
              <span className="sr-only">{t("monitor.limits")}</span>
            </th>
          </tr>
        </thead>
        <tbody
          ref={body}
          onPointerEnter={() => hold("pointer", true)}
          onPointerLeave={() => hold("pointer", false)}
          onFocus={() => hold("focus", true)}
          onBlur={(e) => !e.currentTarget.contains(e.relatedTarget) && hold("focus", false)}
        >
          {rows.map((i) => {
            const a = accounts.get(i.accountId);
            const m = byInst.get(i.id);
            const h = hist.get(i.id);
            const name = nameOf(i, a);
            const pid = t("launch.running.pid", { pid: i.pid });
            const gpu = gpuFact(i, adapters);
            const tuned = tunedTag(i.tuned);
            return (
              <tr key={i.id} data-id={i.id}>
                <td className="mon-acc">
                  <span className="mon-who">
                    {a ? <Avatar account={a} size={20} /> : <span className="w-5 h-5 flex-none" />}
                    <span className="truncate" data-tip={`${name} · ${pid}`}>
                      {name}
                      <span className="sr-only"> {pid}</span>
                    </span>
                    {i.appliedLimits.boost && (
                      <span className="tag" data-tip={t("dashboard.boostedHint")} tabIndex={0}>
                        {t("dashboard.boosted")}
                      </span>
                    )}
                    {tuned && (
                      <span
                        className="tag"
                        data-tone={i.tuned?.level ? "busy" : undefined}
                        data-tip={t(i.tuned?.level ? "tuner.tag.heldHint" : "tuner.exemptHint")}
                        tabIndex={0}
                      >
                        {t(tuned.key, tuned.params)}
                      </span>
                    )}
                    {gpu?.other && (
                      <span className="tag" style={{ color: "var(--attention)" }} data-tip={gpu.tip} tabIndex={0}>
                        {gpu.label}
                      </span>
                    )}
                  </span>
                </td>
                <td>
                  <span className="mon-state" data-tip={i.note ?? undefined}>
                    <StatusPill tone={STATE_TONE[i.state]} label={STATES[i.state][0]} detail={i.note ?? undefined} />
                  </span>
                </td>
                <td className="mon-num">{cell(m && pct(m.cpuPct))}</td>
                <td className="mon-trend">
                  <Sparkline values={h?.cpu} floor={10} zero label={t("monitor.cpu")} format={pct} />
                </td>
                <td className="mon-num" data-tip={m && t("monitor.commit", { mb: mb(m.privateMb) })}>
                  {cell(m && mb(m.memoryMb))}
                </td>
                <td className="mon-trend">
                  <Sparkline values={h?.mem} floor={64} label={t("monitor.memory")} format={mb} />
                </td>
                <td className="mon-num">{cell(m && mb(m.privateMb))}</td>
                <td className="mon-num">{cell(m && pct(m.gpuPct))}</td>
                <td className="mon-num">{cell(m && mbOr(m.gpuMemMb))}</td>
                <td className="mon-num">{cell(m && (m.fps === null ? "" : whole(m.fps)))}</td>
                <td className="mon-num">{cell(m && (m.fpsLow === null ? "" : whole(m.fpsLow)))}</td>
                <td className="mon-num">{cell(m && rate(m.readBps))}</td>
                <td className="mon-num">{cell(m && rate(m.writeBps))}</td>
                <td className="mon-num">{cell(uptime(i.startedAt, now))}</td>
                <td className="mon-num">{cell(fmtNum(i.rejoins))}</td>
                <td className="mon-act">
                  <Button
                    size="sm"
                    variant="ghost"
                    aria-label={t("launch.running.limitsFor", { name })}
                    onClick={() => onLimits(i.id)}
                  >
                    {t("home.limits")}
                  </Button>
                </td>
              </tr>
            );
          })}
        </tbody>
      </table>
    </div>
  );
}
