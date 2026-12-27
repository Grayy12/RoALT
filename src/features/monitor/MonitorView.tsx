import "./monitor.css";
import { useState } from "react";
import { AnimatePresence, motion } from "motion/react";
import { asError, type AccountSummary, type ClientMetrics } from "../../api";
import { requestNavigation } from "../../app/navigation";
import { useInstances, useMetrics, useOwnUsage } from "../../data";
import { t } from "../../i18n";
import { Button } from "../../ui/Button";
import { Icon } from "../../ui/Icon";
import { Collapse, RISE, SPRING, TWEEN } from "../../ui/motion";
import { friendly } from "../../ui/Toast";
import { LimitsDialog } from "../dashboard/LimitsDialog";
import { isRunning } from "../launch/Running";
import { ClientTable } from "./ClientTable";
import { LivePill } from "./LivePill";
import { nameOf } from "./nameOf";
import { push, type Series } from "./series";
import { Summary } from "./Summary";

function Problem({ error, onRetry }: { error: unknown; onRetry: () => void }) {
  return (
    <div className="notice" data-tone="attention" role="alert">
      <Icon name="alert" className="text-attention" />
      <span className="flex-1 min-w-0">{friendly(asError(error))}</span>
      <Button size="md" icon="refresh" onClick={onRetry}>
        {t("common.tryAgain")}
      </Button>
    </div>
  );
}

export function MonitorView({ accounts }: { accounts: AccountSummary[] }) {
  const instances = useInstances();
  const metrics = useMetrics();
  const running = (instances.data ?? []).filter(isRunning);
  const [hist, setHist] = useState<{ per: ReadonlyMap<string, Series>; totals: Series }>({
    per: new Map(),
    totals: { cpu: [], mem: [] },
  });
  const [limitsFor, setLimitsFor] = useState<string | null>(null);
  const byId = new Map(accounts.map((a) => [a.id, a]));
  const byInst = new Map((metrics.data ?? []).map((m) => [m.instanceId, m]));

  const { data } = metrics;
  const [seen, setSeen] = useState<ClientMetrics[]>();
  if (data && data !== seen) {
    setSeen(data);
    setHist((old) => {
      const per = new Map<string, Series>();
      for (const m of data) {
        const s = old.per.get(m.instanceId) ?? { cpu: [], mem: [] };
        per.set(m.instanceId, { cpu: m.cpuPct === null ? s.cpu : push(s.cpu, m.cpuPct), mem: push(s.mem, m.memoryMb) });
      }
      const cpu = data.reduce((n, m) => n + (m.cpuPct ?? 0), 0);
      const mem = data.reduce((n, m) => n + m.memoryMb, 0);
      if (!data.length) return { per, totals: { cpu: [], mem: [] } };
      return { per, totals: { cpu: push(old.totals.cpu, cpu), mem: push(old.totals.mem, mem) } };
    });
  }

  const view = instances.error ? "error" : !instances.data ? "loading" : running.length ? "live" : "empty";
  const own = useOwnUsage(view === "live").data;
  const limited = running.find((i) => i.id === limitsFor);

  return (
    <main className="mon scroll flex-1 min-w-0 min-h-0 page pb-6 flex flex-col gap-6">
      <header className="flex flex-wrap items-center gap-x-4 gap-y-2">
        <h1 className="page-title">{t("monitor.title")}</h1>
        <AnimatePresence initial={false}>
          {running.length > 0 && <LivePill key="live" running={running} beat={metrics.dataUpdatedAt} />}
        </AnimatePresence>
      </header>

      <AnimatePresence mode="wait" initial={false}>
        <motion.div
          key={view}
          className={view === "live" ? "flex-1 min-h-0 flex flex-col" : undefined}
          initial={{ opacity: 0, y: RISE.md }}
          animate={{ opacity: 1, y: 0, transition: SPRING.smooth }}
          exit={{ opacity: 0, transition: TWEEN.exit }}
        >
          {view === "error" ? (
            <Problem error={instances.error} onRetry={() => void instances.refetch()} />
          ) : view === "loading" ? (
            <p className="mon-wait">{t("common.loading")}</p>
          ) : view === "empty" ? (
            <div className="empty">
              <p>{t("monitor.empty")}</p>
              <Button variant="primary" icon="play" onClick={() => requestNavigation("launch")}>
                {t("common.launch")}
              </Button>
            </div>
          ) : (
            <>
              <Summary clients={running.length} list={metrics.data} totals={hist.totals} own={own} />
              <Collapse open={!!metrics.error} className="pt-6">
                <Problem error={metrics.error} onRetry={() => void metrics.refetch()} />
              </Collapse>
              <ClientTable running={running} byInst={byInst} hist={hist.per} accounts={byId} onLimits={setLimitsFor} />
            </>
          )}
        </motion.div>
      </AnimatePresence>

      <LimitsDialog
        instanceId={limited?.id ?? null}
        name={limited ? nameOf(limited, byId.get(limited.accountId)) : ""}
        onClose={() => setLimitsFor(null)}
      />
    </main>
  );
}
