import { api, asError, type AccountSummary, type Group, type Instance } from "../../api";
import { browseAs } from "../../app/navigation";
import { useAccountInfo } from "../../data";
import { t } from "../../i18n";
import { Disclosure, Skeleton } from "../../ui/Bits";
import { Button } from "../../ui/Button";
import { friendly, toastError } from "../../ui/Toast";
import { STATES } from "../launch/Running";
import { Section } from "./DetailSection";
import { Checkup } from "./detailOverview/Checkup";
import { Organise } from "./detailOverview/Organise";
import { PresenceBlock } from "./detailOverview/PresenceBlock";
import { RecentServers } from "./detailOverview/RecentServers";
import { RobloxDetails } from "./detailOverview/RobloxDetails";
import { StatusLine } from "./detailOverview/StatusLine";
import { signInAgain } from "./SignInAgainDialog";

const STAGE_SHAPE: Record<Instance["state"], "ring" | "dot" | "diamond"> = {
  starting: "ring",
  joining: "ring",
  inGame: "dot",
  atHome: "dot",
  disconnected: "diamond",
  exited: "ring",
};

export function DetailOverview({
  account: a,
  groups,
  checking,
  instance,
  onValidate,
  onLaunch,
  onRemove,
}: {
  account: AccountSummary;
  groups: Group[];
  checking: boolean;
  instance?: Instance;
  onValidate: () => void;
  onLaunch: () => void;
  onRemove: () => void;
}) {
  const info = useAccountInfo(a.id);
  const d = info.data?.userId === a.userId ? info.data : undefined;
  const infoError = info.isError && !d && (
    <div className="flex flex-col items-start gap-3">
      <p role="alert" className="alert">
        {friendly(asError(info.error))}
      </p>
      <Button size="md" icon="refresh" busy={info.isFetching} onClick={() => info.refetch()}>
        {t("common.tryAgain")}
      </Button>
    </div>
  );

  return (
    <>
      <Section>
        <StatusLine account={a} checking={checking} onValidate={a.status !== "unknown" ? onValidate : undefined} />
        {instance ? (
          <div className="flex items-center justify-between gap-3">
            <span className="flex items-center gap-2 min-w-0 text-fg-2">
              <span
                aria-hidden="true"
                className="status-mark"
                data-shape={STAGE_SHAPE[instance.state]}
                style={{ color: STATES[instance.state][1] }}
              />
              <span className="truncate">
                {t("play.already")} · {STATES[instance.state][0]}
              </span>
            </span>
            <Button size="md" icon="monitor" onClick={() => api.instanceShow(instance.id, "focus").catch(toastError)}>
              {t("home.show")}
            </Button>
          </div>
        ) : a.status === "valid" ? (
          <Button icon="play" block onClick={onLaunch}>
            {t("common.playEllipsis")}
          </Button>
        ) : a.status === "unknown" ? (
          <Button icon="refresh" block busy={checking} onClick={onValidate}>
            {t("accounts.menu.validate")}
          </Button>
        ) : (
          <Button icon="signin" block onClick={() => signInAgain([a.id])}>
            {t("accounts.detail.signInAgain")}
          </Button>
        )}
        {a.standing === "warned" && (
          <Button size="md" iconEnd="external" onClick={() => browseAs(a.id, "not-approved")}>
            {t("accounts.standing.open")}
          </Button>
        )}
      </Section>

      <Section label={t("accounts.detail.presence")}>
        {d ? <PresenceBlock p={d.presence} /> : infoError || <Skeleton width={160} height={18} />}
      </Section>

      <RecentServers account={a} playing={!!instance} />
      <Organise account={a} groups={groups} />

      {a.main && d && (
        <Section label={t("accounts.checkup.title")}>
          <Checkup account={a} d={d} />
        </Section>
      )}

      <Section>
        <Disclosure summary={t("accounts.detail.more")}>
          <RobloxDetails
            account={a}
            d={d}
            loading={!d && !info.isError}
            failed={!!infoError}
            fetching={info.isFetching}
          />
        </Disclosure>
      </Section>

      <Section>
        <Button variant="danger" icon="trash" block onClick={onRemove}>
          {t("accounts.detail.removeEllipsis")}
        </Button>
      </Section>
    </>
  );
}
