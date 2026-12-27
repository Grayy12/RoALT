import { useId, useState, type ReactNode } from "react";
import { useQuery, useQueryClient, type UseQueryResult } from "@tanstack/react-query";
import { usePlatformOs } from "../../../app/platform";
import { api, asError } from "../../../api";
import { qk } from "../../../data";
import { fmtClock, t, type Key } from "../../../i18n";
import { Skeleton } from "../../../ui/Bits";
import { Button } from "../../../ui/Button";
import { Checkbox, Field } from "../../../ui/Field";
import { Morph, Swap } from "../../../ui/motion";
import { Popover, useAnchor } from "../../../ui/Popover";
import { friendly, toast } from "../../../ui/Toast";
import { useNow } from "../../launch/Running";
import { useRow } from "../kit/rowError";
import { SettingRow } from "../kit/SettingRow";

const SHUTDOWN_PRESETS = [30, 60, 120, 240, 480];

function duration(secs: number) {
  const h = Math.floor(secs / 3600);
  const m = Math.floor((secs % 3600) / 60);
  const s = Math.floor(secs % 60);
  const pad = (n: number) => String(n).padStart(2, "0");
  return h
    ? t("settings.durHours", { h, m: pad(m) })
    : m
      ? t("settings.durMinutes", { m, s: pad(s) })
      : t("settings.durSeconds", { s });
}

function nextAt(hhmm: string) {
  const [h, m] = hhmm.split(":").map(Number);
  const at = new Date();
  at.setHours(h, m, 0, 0);
  if (at.getTime() <= Date.now()) at.setDate(at.getDate() + 1);
  return at.getTime();
}

function Countdown({ at, label }: { at: number; label: Key }) {
  const now = useNow(1000);
  return (
    <span className="mono text-[13px]" role="timer">
      {t(label, { left: duration(Math.max(0, (at - now) / 1000)), time: fmtClock(at) })}
    </span>
  );
}

type When = { atMs?: number; inSecs?: number };
type TimerLabels = { title: Key; atLabel: Key; set: Key; off: Key; left: Key };

function TimerControls({
  status,
  queryKey,
  schedule,
  cancel,
  labels,
  children,
}: {
  status: UseQueryResult<number | null>;
  queryKey: readonly string[];
  schedule: (when: When) => Promise<number | null>;
  cancel: () => Promise<number | null>;
  labels: TimerLabels;
  children?: ReactNode;
}) {
  const row = useRow();
  const qc = useQueryClient();
  const [time, setTime] = useState("");
  const [busy, setBusy] = useState(false);
  const [open, setOpen] = useState(false);
  const anchor = useAnchor();
  const pop = useId();
  const run = (p: Promise<number | null>, done: (at: number | null) => string) => {
    setBusy(true);
    row.setError(null);
    p.then((at) => {
      qc.setQueryData(queryKey, at);
      toast(done(at));
    }, row.fail).finally(() => {
      document.getElementById(pop)?.hidePopover();
      setBusy(false);
      row.refocus(qc.getQueryData(queryKey) == null ? "[popovertarget]" : "[data-cancel]");
    });
  };
  const set = (when: When) => run(schedule(when), (at) => t(labels.set, { time: fmtClock(at ?? 0) }));

  if (status.isError)
    return (
      <Button size="md" onClick={() => void status.refetch()}>
        {t("common.tryAgain")}
      </Button>
    );
  if (status.data === undefined) return <Skeleton width={104} height={34} radius={999} />;
  const at = status.data;
  return (
    <Morph innerClassName="gap-3">
      <Swap k={at === null ? "idle" : "set"}>
        {at === null ? (
          <>
            <Button
              size="md"
              popoverTarget={pop}
              style={anchor.style}
              aria-haspopup="dialog"
              aria-expanded={open}
              disabled={busy}
            >
              {t("settings.shutdownSchedule")}
            </Button>
            <Popover
              id={pop}
              anchor={anchor.name}
              placement="below-end"
              role="dialog"
              label={t(labels.title)}
              onToggle={(on) => {
                setOpen(on);
                if (on)
                  requestAnimationFrame(() =>
                    document.getElementById(pop)?.querySelector<HTMLElement>("button:not(:disabled)")?.focus(),
                  );
              }}
              className="w-[296px]"
            >
              <div className="flex flex-col gap-4 p-2.5">
                <div className="flex flex-wrap gap-1.5">
                  {SHUTDOWN_PRESETS.map((m) => (
                    <Button key={m} size="sm" className="mono" disabled={busy} onClick={() => set({ inSecs: m * 60 })}>
                      {m < 60 ? t("settings.minutesShort", { n: m }) : t("settings.hoursShort", { n: m / 60 })}
                    </Button>
                  ))}
                </div>
                <Field label={t(labels.atLabel)}>
                  {({ id }) => (
                    <span className="flex items-center gap-2">
                      <input
                        id={id}
                        className="field mono flex-1 min-w-0"
                        type="time"
                        value={time}
                        onChange={(e) => setTime(e.target.value)}
                      />
                      <Button size="sm" disabled={busy || !time} onClick={() => set({ atMs: nextAt(time) })}>
                        {t("settings.atThisTime")}
                      </Button>
                    </span>
                  )}
                </Field>
                {children}
              </div>
            </Popover>
          </>
        ) : (
          <>
            <Countdown at={at} label={labels.left} />
            <Button
              size="md"
              busy={busy}
              disabled={busy}
              data-cancel
              onClick={() => run(cancel(), () => t(labels.off))}
            >
              {t("common.cancel")}
            </Button>
          </>
        )}
      </Swap>
    </Morph>
  );
}

const SHUTDOWN_LABELS: TimerLabels = {
  title: "settings.shutdown",
  atLabel: "settings.shutdownAtLabel",
  set: "settings.shutdownAt",
  off: "settings.shutdownOff",
  left: "settings.shutdownIn",
};
const CLOSE_AT_LABELS: TimerLabels = {
  title: "settings.closeAt",
  atLabel: "settings.closeAtLabel",
  set: "settings.closeAtSet",
  off: "settings.closeAtOff",
  left: "settings.closeAtIn",
};

export function ShutdownRow() {
  const os = usePlatformOs();
  const [closeClients, setCloseClients] = useState(true);
  const status = useQuery({ queryKey: qk.shutdown, queryFn: api.shutdownStatus, staleTime: 0 });
  return (
    <SettingRow
      id="shutdown"
      detail={status.isError && <span className="alert">{friendly(asError(status.error))}</span>}
      more={
        <p>
          {t(
            os !== "windows"
              ? "settings.shutdownHintOwn"
              : closeClients
                ? "settings.shutdownHintClose"
                : "settings.shutdownHint",
          )}
        </p>
      }
    >
      <TimerControls
        status={status}
        queryKey={qk.shutdown}
        schedule={(w) => api.shutdownSchedule(w, closeClients)}
        cancel={api.shutdownCancel}
        labels={SHUTDOWN_LABELS}
      >
        <Checkbox checked={closeClients} onChange={setCloseClients} label={t("settings.closeClientsFirst")} />
      </TimerControls>
    </SettingRow>
  );
}

export function CloseAtRow() {
  const status = useQuery({ queryKey: qk.closeAt, queryFn: api.closeAtStatus, staleTime: 0 });
  return (
    <SettingRow
      id="closeAt"
      detail={status.isError && <span className="alert">{friendly(asError(status.error))}</span>}
      more={<p>{t("settings.closeAtHint")}</p>}
    >
      <TimerControls
        status={status}
        queryKey={qk.closeAt}
        schedule={api.closeAtSchedule}
        cancel={api.closeAtCancel}
        labels={CLOSE_AT_LABELS}
      />
    </SettingRow>
  );
}
