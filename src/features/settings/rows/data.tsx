import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { open as openFile } from "@tauri-apps/plugin-dialog";
import { api, asError } from "../../../api";
import { qk } from "../../../data";
import { fmtNum, t, tx } from "../../../i18n";
import { Skeleton } from "../../../ui/Bits";
import { Button } from "../../../ui/Button";
import { Switch } from "../../../ui/controls";
import { ConfirmDialog } from "../../../ui/Dialog";
import { friendly } from "../../../ui/Toast";
import { ActionButton } from "../kit/ActionButton";
import { useRow } from "../kit/rowError";
import { SettingRow } from "../kit/SettingRow";

function FolderActions({ movable }: { movable: boolean }) {
  const row = useRow();
  const [to, setTo] = useState<string | null>(null);
  const [moving, setMoving] = useState(false);
  async function pick() {
    const path = await openFile({ directory: true, multiple: false, title: t("settings.moveDialog") }).catch(row.fail);
    if (path) setTo(path);
  }
  const move = () => {
    setMoving(true);
    api.dataDirMove(to!).catch((e) => {
      row.fail(e);
      setMoving(false);
      setTo(null);
    });
  };
  return (
    <>
      <Button size="md" onClick={() => api.dataDirOpen().catch(row.fail)}>
        {t("common.open")}
      </Button>
      <Button size="md" data-tip={t("settings.openLogsHint")} onClick={() => api.logsOpen().catch(row.fail)}>
        {t("settings.openLogs")}
      </Button>
      {movable && (
        <Button size="md" onClick={() => void pick()}>
          {t("settings.moveEllipsis")}
        </Button>
      )}
      <ConfirmDialog
        open={!!to}
        onClose={() => !moving && setTo(null)}
        onConfirm={() => !moving && move()}
        busy={moving}
        title={t("settings.moveTitle")}
        text={tx("settings.moveText", { path: <span className="mono text-fg break-all">{to}</span> })}
        confirmLabel={moving ? t("settings.moving") : t("settings.moveRestart")}
        safe
      />
    </>
  );
}

export function DataFolderRow() {
  const dir = useQuery({ queryKey: qk.dataDir, queryFn: api.dataDirInfo });
  const d = dir.data;
  return (
    <SettingRow
      id="dataFolder"
      detail={
        d ? (
          <span className="mono block truncate selectable text-fg-2" title={d.path}>
            {d.path}
          </span>
        ) : dir.isError ? (
          <span className="alert">{friendly(asError(dir.error))}</span>
        ) : (
          <Skeleton width={260} height={12} className="mt-1" />
        )
      }
    >
      <FolderActions movable={!!d && !d.overridden} />
    </SettingRow>
  );
}

function CleanLogs() {
  const row = useRow();
  const [busy, setBusy] = useState(false);
  const clean = () => {
    setBusy(true);
    row.setError(null);
    row.setResult(null);
    api
      .logsClean()
      .then(
        (r) =>
          row.setResult(
            r.files
              ? t("settings.logsDeleted", {
                  count: r.files,
                  mb: fmtNum(r.bytes / 1048576, { minimumFractionDigits: 1, maximumFractionDigits: 1 }),
                })
              : t("settings.logsNone"),
          ),
        row.fail,
      )
      .finally(() => setBusy(false));
  };
  return (
    <>
      <ActionButton busy={busy} label={t("settings.cleanNow")} busyLabel={t("settings.cleaning")} onRun={clean} />
      <Switch
        label={t("settings.cleanLogs")}
        checked={row.ctx.s.cleanLogs}
        onChange={(cleanLogs) => void row.write({ cleanLogs })}
        describedBy={row.describedBy}
      />
    </>
  );
}

export function CleanLogsRow() {
  return (
    <SettingRow id="cleanLogs">
      <CleanLogs />
    </SettingRow>
  );
}

function ResetBrowserData() {
  const row = useRow();
  const [busy, setBusy] = useState(false);
  const reset = () => {
    setBusy(true);
    row.setError(null);
    row.setResult(null);
    api
      .browserDataReset()
      .then(
        (done) => (done ? row.setResult(t("settings.browserDataDone")) : row.setError(t("settings.browserDataBusy"))),
        row.fail,
      )
      .finally(() => setBusy(false));
  };
  return (
    <Button size="md" busy={busy} aria-describedby={row.describedBy} onClick={() => !busy && reset()}>
      {t("settings.browserDataReset")}
    </Button>
  );
}

export function BrowserDataRow() {
  return (
    <SettingRow id="browserData">
      <ResetBrowserData />
    </SettingRow>
  );
}
