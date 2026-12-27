import { api, type ActivityEvent, type ActivityKind, type CrashKind } from "../../api";
import { qk, useActivity } from "../../data";
import { fmtDate, t } from "../../i18n";
import { accountName, ago, Avatar } from "../accounts/shared";
import { tunedActivity } from "../dashboard/home/decisionText";
import { EventList } from "./EventList";
import { ACTIVITY_KINDS, CRASH_KINDS } from "./kinds";

const detailOf = (e: ActivityEvent) => {
  if (e.kind === "restart" && e.detail && e.detail in CRASH_KINDS) return t(CRASH_KINDS[e.detail as CrashKind]);
  if (e.kind === "held") return t(e.detail === "on" ? "common.on" : "common.off");
  if (e.kind === "closed" && e.detail === "timer") return t("activity.closedTimer");
  if (e.kind === "closed" && e.detail === "memory") return t("activity.closedMemory");
  if (e.kind === "closed" && e.detail === "tuner") return t("activity.closedTuner");
  if (e.kind === "tuned")
    return (
      tunedActivity(e.detail)
        .map((l) => t(l.key, l.params))
        .join(" · ") || e.detail
    );
  return e.detail;
};

export function ActivityList() {
  return (
    <EventList
      events={useActivity()}
      queryKey={qk.activity}
      lead="activity.lead"
      empty="activity.emptyText"
      csv={{ name: "RoALT-activity", hint: "activity.csvHint", export: api.activityExport }}
      kinds={(all) =>
        (Object.keys(ACTIVITY_KINDS) as ActivityKind[])
          .filter((k) => all.some((e) => e.kind === k))
          .map((k) => ({ value: k, label: t(ACTIVITY_KINDS[k]) }))
      }
      page={100}
      className="panel activity-list"
      row={(e, a) => (
        <li key={e.id} className="activity-row">
          <span className="meta tabular-nums" data-tip={ago(e.at)} tabIndex={0}>
            {fmtDate(e.at, { day: "numeric", month: "short", hour: "numeric", minute: "2-digit" })}
          </span>
          <span className="crashes-who">
            {a ? (
              <>
                <Avatar account={a} size={20} />
                <span className="truncate">{accountName(a)}</span>
              </>
            ) : (
              e.accountId === null && <span className="truncate">{t("activity.allClients")}</span>
            )}
          </span>
          <span className="font-medium">{t(ACTIVITY_KINDS[e.kind])}</span>
          {e.detail && <span className="mono text-xs text-fg-2 break-words selectable min-w-0">{detailOf(e)}</span>}
        </li>
      )}
    />
  );
}
