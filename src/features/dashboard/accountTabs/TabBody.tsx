import { useState, type Dispatch, type SetStateAction } from "react";
import { api, type AccountSummary, type Instance } from "../../../api";
import { t } from "../../../i18n";
import { Disclosure } from "../../../ui/Bits";
import { Button } from "../../../ui/Button";
import { StatusPill } from "../../../ui/Status";
import { toastError } from "../../../ui/Toast";
import { DetailOverrides } from "../../accounts/DetailOverrides";
import { accountName, Avatar } from "../../accounts/shared";
import { FavouritesRow } from "../../launch/Favourites";
import { LaunchButton } from "../../launch/LaunchButton";
import { launchOne } from "../../launch/launchQueue";
import { isLive, isRunning, STATE_TONE, STATES } from "../../launch/Running";
import { TargetField } from "../../launch/TargetField";
import { draftFor, readDraft, type Draft } from "../../launch/target";
import { AccountColumn } from "../AccountColumn";
import { storedText, type HomeTab } from "../homeLayout";

export function TabBody({
  tab,
  account: a,
  accounts,
  instances,
  status,
  block,
  why,
  onDraft,
}: {
  tab: HomeTab;
  account: AccountSummary;
  accounts: AccountSummary[];
  instances: Instance[];
  status: HomeTab["status"];
  block: string | null;
  why: string | null;
  onDraft: Dispatch<SetStateAction<Draft>>;
}) {
  const { draft } = tab;
  const { usable, pending } = readDraft(draft);
  const mine = instances.filter((i) => i.accountId === a.id);
  const inst = mine.find(isLive) ?? mine.find(isRunning);
  const live = !!inst && isLive(inst);
  const busy = status === "queued" || status === "launching";
  const name = accountName(a);
  const valid = a.status === "valid";
  const can = usable || pending;
  const unsaved = usable && !pending && !storedText(draft);
  const [own] = useState(
    () =>
      !!a.fpsCap ||
      !!a.launchArgs ||
      a.fullQuality ||
      a.allowDisconnect ||
      a.rejoinSameServer ||
      a.discordMuted ||
      a.profile?.muteOnLaunch !== undefined ||
      Object.keys(a.customFlags).length > 0,
  );
  return (
    <div className="home-tab-cols">
      <section aria-labelledby="home-tab-where" className="panel home-tab-body">
        <div className="flex flex-wrap items-start gap-x-3 gap-y-2">
          <Avatar account={a} size={40} />
          <div className="flex-[1_1_160px] min-w-0 flex flex-col">
            <h2 id="home-tab-where" className="section-title truncate">
              {name}
            </h2>
            <span className="text-[13px] text-fg-2 truncate">@{a.username}</span>
          </div>
          {inst && (
            <span className="flex items-center gap-2 min-h-10">
              <StatusPill
                tone={STATE_TONE[inst.state]}
                label={STATES[inst.state][0]}
                pulse={inst.state === "starting" || inst.state === "joining"}
              />
              <Button size="md" icon="eye" onClick={() => api.instanceShow(inst.id, "focus").catch(toastError)}>
                {t("home.show")}
              </Button>
            </span>
          )}
          {!live && (
            <LaunchButton
              label={can ? t("launch.launchAs", { name }) : t("play.chooseWhere")}
              disabled={!valid || !can || block !== null}
              reason={!valid ? t("launch.onlyValid") : can ? why : null}
              shortcut
              onLaunch={() => void launchOne(a, { draft, setDraft: onDraft })}
            />
          )}
        </div>
        <p role="status" className="empty:hidden text-[13px]">
          {status === "queued" ? (
            <span className="text-fg-2">{t("dashboard.tabs.queued")}</span>
          ) : status === "failed" ? (
            <span className="alert">{t("dashboard.tabs.failed")}</span>
          ) : null}
        </p>
        <TargetField id="home-tab-target" draft={draft} setDraft={onDraft} disabled={busy} />
        {unsaved && <p className="-mt-2 text-[13px] text-fg-3">{t("dashboard.tabs.notSaved")}</p>}
        <FavouritesRow
          accounts={accounts}
          active={draft.favId}
          onPick={(f) => !busy && onDraft(draftFor(f.target, f.id, f.name))}
        />
        <Disclosure summary={t("dashboard.tabs.options")} defaultOpen={own} className="home-tab-opts">
          <DetailOverrides account={a} />
        </Disclosure>
      </section>
      <AccountColumn account={a} inst={inst} />
    </div>
  );
}
