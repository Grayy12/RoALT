import { Fragment, useRef, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { api, asError, type AccountSummary, type Favourite, type TimetableRule } from "../../api";
import { VIEW_NAME } from "../../app/navigation";
import { qk, removeLater, useAccounts, useFavourites, useTimetable } from "../../data";
import { fmtList, isRtl, t } from "../../i18n";
import { Skeleton } from "../../ui/Bits";
import { Button, IconButton } from "../../ui/Button";
import { Switch } from "../../ui/controls";
import { friendly, toastError } from "../../ui/Toast";
import { accountName } from "../accounts/shared";
import { useJumpTarget } from "../settings/jump";
import { SettingSection } from "../settings/kit/SettingSection";
import { TimetableDialog } from "./TimetableDialog";
import { fmtRun, nextRun, repeats } from "./when";

const inOrder = <T extends { id: number }>(ids: number[], list: T[]) =>
  ids.flatMap((id) => list.find((x) => x.id === id) ?? []);

export function TimetablePanel({ block }: { block?: string }) {
  const ref = useRef<HTMLDivElement>(null);
  useJumpTarget("timetable", ref);
  const rules = useTimetable();
  const accounts = useAccounts().data ?? [];
  const favourites = useFavourites();
  const [editing, setEditing] = useState<TimetableRule | null>(null);
  const [open, setOpen] = useState(false);
  const edit = (rule: TimetableRule | null) => {
    setEditing(rule);
    setOpen(true);
  };
  const noFavourites = favourites.data?.length === 0;

  return (
    <SettingSection sub label="timetable.title" block={block}>
      <div ref={ref} className="set-row">
        <div className="set-line">
          <div className="set-text set-hint">
            <p>{t("timetable.hint")}</p>
            {noFavourites && (
              <p className="mt-1 text-fg">{t("timetable.noFavourites", { play: t(VIEW_NAME.launch) })}</p>
            )}
          </div>
          <div className="set-control">
            {rules.isError ? (
              <>
                <span className="alert">{friendly(asError(rules.error))}</span>
                <Button size="md" onClick={() => void rules.refetch()}>
                  {t("common.tryAgain")}
                </Button>
              </>
            ) : rules.isPending ? (
              <Skeleton width={140} height={34} radius={999} />
            ) : (
              <Button size="md" icon="plus" disabled={noFavourites} onClick={() => edit(null)}>
                {t("timetable.add")}
              </Button>
            )}
          </div>
        </div>
      </div>
      {rules.data?.map((rule) => (
        <Rule
          key={rule.id}
          rule={rule}
          accounts={accounts}
          favourites={favourites.data ?? []}
          onEdit={() => edit(rule)}
        />
      ))}
      <TimetableDialog
        open={open}
        onClose={() => setOpen(false)}
        rule={editing}
        accounts={accounts}
        favourites={favourites.data ?? []}
      />
    </SettingSection>
  );
}

function Rule({
  rule,
  accounts,
  favourites,
  onEdit,
}: {
  rule: TimetableRule;
  accounts: AccountSummary[];
  favourites: Favourite[];
  onEdit: () => void;
}) {
  const qc = useQueryClient();
  const names = (ids: number[]) => fmtList(inOrder(ids, accounts).map(accountName));
  const stops = inOrder(rule.favouriteIds, favourites);
  const who = names(rule.accountIds);
  const missing = !stops.length ? "timetable.needsFavourite" : !who ? "timetable.needsAccount" : null;
  const next = rule.next && favourites.find((f) => f.id === rule.next?.favouriteId);

  const turn = (enabled: boolean) => {
    qc.setQueryData<TimetableRule[]>(qk.timetable, (l) => l?.map((r) => (r.id === rule.id ? { ...r, enabled } : r)));
    api
      .timetableSave({ ...rule, enabled })
      .catch(toastError)
      .finally(() => void qc.invalidateQueries({ queryKey: qk.timetable }));
  };
  const remove = () =>
    removeLater("timetable", [rule.id], t("timetable.deleted"), () =>
      api
        .timetableRemove(rule.id)
        .then(() => qc.setQueryData<TimetableRule[]>(qk.timetable, (l) => l?.filter((r) => r.id !== rule.id))),
    );

  return (
    <div className="set-row" role="group" aria-label={who || t("timetable.title")}>
      <div className="set-line">
        <div className="set-text">
          <p className="set-label line-clamp-2">{who || t("timetable.title")}</p>
          <p className="set-hint">
            {stops.map((f, i) => (
              <Fragment key={f.id}>
                {i > 0 && (isRtl() ? " ← " : " → ")}
                <bdi>{f.name}</bdi>
              </Fragment>
            ))}
          </p>
          <div className="set-detail">
            <p>{repeats(rule)}</p>
            {missing ? (
              <p className="text-attention">{t(missing)}</p>
            ) : (
              rule.enabled &&
              rule.next &&
              next && <p>{t("timetable.next", { time: nextRun(rule, rule.next.date), name: next.name })}</p>
            )}
            {rule.lastRun && <LastRun run={rule.lastRun} skipped={names(rule.lastRun.skipped)} />}
          </div>
        </div>
        <div className="set-control">
          <IconButton icon="pencil" size="sm" label={`${t("timetable.edit")}: ${who}`} onClick={onEdit} />
          <IconButton icon="trash" size="sm" label={`${t("timetable.delete")}: ${who}`} onClick={remove} />
          <Switch
            checked={rule.enabled}
            disabled={!!missing}
            label={`${t("timetable.title")}: ${who}`}
            onChange={turn}
          />
        </div>
      </div>
    </div>
  );
}

function LastRun({ run, skipped }: { run: NonNullable<TimetableRule["lastRun"]>; skipped: string }) {
  const what = { time: fmtRun(run.at), name: run.favourite, count: run.moved };
  return (
    <p>
      {run.moved ? t("timetable.lastRun", what) : t("timetable.lastRunNobody", what)}
      {skipped && ` ${t("timetable.skipped", { accounts: skipped })}`}
    </p>
  );
}
