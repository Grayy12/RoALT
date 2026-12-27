import { useEffect, useState, type FormEvent, type RefObject } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { api, asError, type AccountSummary, type Favourite, type TimetableRule } from "../../api";
import { qk } from "../../data";
import { t } from "../../i18n";
import { Chip } from "../../ui/Bits";
import { Button } from "../../ui/Button";
import { NumberField, Switch } from "../../ui/controls";
import { Dialog } from "../../ui/Dialog";
import { Field } from "../../ui/Field";
import { Icon } from "../../ui/Icon";
import { Collapse } from "../../ui/motion";
import { friendly, toast } from "../../ui/Toast";
import { reordered } from "../dashboard/homeLayout";
import { useGridDrag } from "../dashboard/useGridDrag";
import { AccountPicker } from "../launch/AccountPicker";
import { FavIcon } from "../launch/Favourites";
import { inputTime, minuteOf } from "./when";

const NEW = { accountIds: [], favouriteIds: [], minuteOfDay: 600, everyDays: 1, startClosed: true };
const NO_TIME = -1;

export function TimetableDialog({
  open,
  onClose,
  rule,
  accounts,
  favourites,
}: {
  open: boolean;
  onClose: () => void;
  rule: TimetableRule | null;
  accounts: AccountSummary[];
  favourites: Favourite[];
}) {
  const qc = useQueryClient();
  const [accountIds, setAccountIds] = useState<number[]>([]);
  const [favouriteIds, setFavouriteIds] = useState<number[]>([]);
  const [time, setTime] = useState("");
  const [everyDays, setEveryDays] = useState(1);
  const [daysError, setDaysError] = useState<string | null>(null);
  const [startClosed, setStartClosed] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    if (!open) return;
    const from = rule ?? NEW;
    setAccountIds(from.accountIds);
    setFavouriteIds(from.favouriteIds);
    setTime(inputTime(from.minuteOfDay));
    setEveryDays(from.everyDays);
    setDaysError(null);
    setStartClosed(from.startClosed);
    setError(null);
  }, [open]);

  const cannotRun = !rule?.accountIds.length || !rule.favouriteIds.length;

  async function submit(e: FormEvent) {
    e.preventDefault();
    if (busy || daysError) return;
    setBusy(true);
    setError(null);
    try {
      await api.timetableSave({
        id: rule?.id,
        accountIds: accounts.filter((a) => accountIds.includes(a.id)).map((a) => a.id),
        favouriteIds,
        minuteOfDay: time ? minuteOf(time) : NO_TIME,
        everyDays,
        startClosed,
        enabled: cannotRun || !!rule?.enabled,
      });
      void qc.invalidateQueries({ queryKey: qk.timetable });
      toast(t("timetable.saved"));
      onClose();
    } catch (err) {
      setError(friendly(asError(err)));
    } finally {
      setBusy(false);
    }
  }

  return (
    <Dialog
      open={open}
      onClose={() => !busy && onClose()}
      title={rule ? t("timetable.edit") : t("timetable.add")}
      width={460}
    >
      <form noValidate onSubmit={(e) => void submit(e)}>
        <div className="dlg-body flex flex-col gap-4">
          <div className="flex flex-col gap-1.5">
            <span aria-hidden="true" className="label">
              {t("accounts.title")}
            </span>
            <AccountPicker
              variant="list"
              accounts={accounts}
              picked={accountIds}
              onPicked={setAccountIds}
              label={t("accounts.title")}
            />
          </div>
          <FavouriteOrder favourites={favourites} picked={favouriteIds} onPicked={setFavouriteIds} />
          <div className="flex flex-wrap items-start gap-x-6 gap-y-4">
            <Field label={t("timetable.time")}>
              {({ id }) => (
                <input
                  id={id}
                  className="field mono"
                  type="time"
                  value={time}
                  onChange={(e) => setTime(e.target.value)}
                />
              )}
            </Field>
            <div className="flex flex-col gap-1.5">
              <span aria-hidden="true" className="label">
                {t("timetable.repeatEvery")}
              </span>
              <NumberField
                name={`${t("timetable.repeatEvery")}, ${t("timetable.days")}`}
                unit={t("timetable.days")}
                short={t("timetable.days")}
                min={1}
                max={30}
                value={everyDays}
                onCommit={setEveryDays}
                onInvalid={setDaysError}
              />
            </div>
          </div>
          <div className="flex items-center justify-between gap-3">
            <span aria-hidden="true">{t("timetable.startClosed")}</span>
            <Switch label={t("timetable.startClosed")} checked={startClosed} onChange={setStartClosed} />
          </div>
          <Collapse open={!!(daysError ?? error)}>
            <p role="alert" className="alert">
              {daysError ?? error}
            </p>
          </Collapse>
        </div>
        <div className="dlg-foot">
          <Button onClick={onClose} disabled={busy}>
            {t("common.cancel")}
          </Button>
          <Button type="submit" variant="primary" busy={busy}>
            {t("common.save")}
          </Button>
        </div>
      </form>
    </Dialog>
  );
}

function FavouriteOrder({
  favourites,
  picked,
  onPicked,
}: {
  favourites: Favourite[];
  picked: number[];
  onPicked: (ids: number[]) => void;
}) {
  const stops = picked.flatMap((id) => favourites.find((f) => f.id === id) ?? []);
  const ids = stops.map((f) => f.id);
  const drag = useGridDrag((from, over) => onPicked(reordered(ids, ids, from, over)), true);
  return (
    <div className="flex flex-col gap-1.5">
      <span aria-hidden="true" className="label">
        {t("launch.fav.title")}
      </span>
      <div role="group" aria-label={t("launch.fav.title")} className="flex flex-wrap gap-1.5">
        {favourites.map((f) => (
          <Chip
            key={f.id}
            small
            pressed={ids.includes(f.id)}
            onClick={() => onPicked(ids.includes(f.id) ? ids.filter((id) => id !== f.id) : [...ids, f.id])}
          >
            <span className="max-w-[200px] truncate">{f.name}</span>
          </Chip>
        ))}
      </div>
      {stops.length > 1 && (
        <ol
          ref={drag.grid as RefObject<HTMLOListElement>}
          aria-label={t("timetable.order")}
          className="sort-col well p-1.5"
        >
          {stops.map((f, i) => (
            <li key={f.id} className="flex items-center gap-2.5 min-h-9 px-1.5 rounded-[10px]">
              <button
                type="button"
                className="grip"
                style={{ opacity: 1 }}
                aria-label={t("accounts.reorder", { name: f.name })}
                {...drag.grip(f.name)}
              >
                <Icon name="grip" size={14} />
              </button>
              <span aria-hidden="true" className="mono text-fg-3">
                {i + 1}
              </span>
              <span className="grid w-[18px] flex-none place-items-center">
                <FavIcon target={f.target} size={18} />
              </span>
              <span className="flex-1 min-w-0 truncate">{f.name}</span>
            </li>
          ))}
        </ol>
      )}
      <span className="text-xs text-fg-3">{t("timetable.orderHint")}</span>
      <span className="sr-only" aria-live="polite">
        {drag.moved}
      </span>
    </div>
  );
}
