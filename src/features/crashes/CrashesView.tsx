import "./crashes.css";

import { api, type AccountSummary, type Crash, type CrashKind } from "../../api";
import { qk, useCrashes, useGame } from "../../data";
import { fmtDate, t } from "../../i18n";
import { Button } from "../../ui/Button";
import { useStored } from "../../ui/stored";
import { Tabs } from "../../ui/Tabs";
import { toastError } from "../../ui/Toast";
import { accountName, ago, Avatar } from "../accounts/shared";
import { uptime } from "../launch/Running";
import { ActivityList } from "./ActivityList";
import { EventList } from "./EventList";
import { FixButton } from "./FixButton";
import { CRASH_KINDS, verdictOf } from "./kinds";

export function CrashCard({ crash: c, account }: { crash: Crash; account?: AccountSummary }) {
  const game = useGame(c.placeId).data;
  const verdict = verdictOf(c);
  return (
    <li className="panel crashes-card">
      <div className="crashes-card-head">
        {account && (
          <span className="crashes-who">
            <Avatar account={account} size={20} />
            <span className="truncate">{accountName(account)}</span>
          </span>
        )}
        <h2 className="font-medium truncate flex-1 min-w-0">{t(CRASH_KINDS[c.kind])}</h2>
        <span
          className="meta"
          title={fmtDate(c.at, { day: "numeric", month: "short", year: "numeric", hour: "numeric", minute: "2-digit" })}
        >
          {ago(c.at)}
        </span>
      </div>
      <p className="text-[13px] text-fg-2">
        {c.placeId !== null && <>{game?.name ?? t("dashboard.place", { id: c.placeId })} · </>}
        {t("launch.crash.after", { time: uptime(0, c.uptimeMs) })}
      </p>
      {c.advice ? (
        <p className="text-[13px] self-start" data-tip={c.reason ?? undefined} tabIndex={0}>
          {c.advice.what}
        </p>
      ) : (
        c.reason && <p className="mono text-xs text-fg-2 break-words selectable">{c.reason}</p>
      )}
      {verdict && <p className="text-[13px]">{verdict}</p>}
      {c.advice?.fix && <FixButton fix={c.advice.fix} accountId={c.accountId} placeId={c.placeId} />}
      {c.hasLog && (
        <Button
          size="sm"
          iconEnd="external"
          className="self-start"
          data-tip={t("crashes.rawLogHint")}
          onClick={() => api.crashOpenLog(c.id).catch(toastError)}
        >
          {t("launch.crash.openLog")}
        </Button>
      )}
    </li>
  );
}

type Tab = "ends" | "activity";

export function CrashesView() {
  const [tab, setTab] = useStored<Tab>("crashesTab", (s) => (s === "activity" ? "activity" : "ends"), String);
  return (
    <main className="scroll flex-1 min-w-0 page">
      <div className="crashes-page">
        <header className="crashes-head">
          <h1 className="page-title">{t("app.nav.crashes")}</h1>
          <Tabs
            label={t("app.nav.crashes")}
            value={tab}
            onChange={setTab}
            panelId="crashes-panel"
            className="self-start"
            items={[
              { value: "ends", label: t("crashes.tabEnds") },
              { value: "activity", label: t("crashes.tabActivity") },
            ]}
          />
        </header>
        <div id="crashes-panel" role="tabpanel">
          {tab === "ends" ? <Ends /> : <ActivityList />}
        </div>
      </div>
    </main>
  );
}

function Ends() {
  return (
    <EventList
      events={useCrashes()}
      queryKey={qk.crashes}
      lead="crashes.lead"
      empty="crashes.emptyText"
      csv={{ name: "RoALT-crashes", hint: "crashes.rawCsvHint", export: api.crashesExport }}
      kinds={() => (Object.keys(CRASH_KINDS) as CrashKind[]).map((k) => ({ value: k, label: t(CRASH_KINDS[k]) }))}
      page={50}
      className="flex flex-col gap-3"
      row={(c, account) => <CrashCard key={c.id} crash={c} account={account} />}
    />
  );
}
