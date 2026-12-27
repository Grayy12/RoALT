import { useEffect, useRef, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { open as openFile, save as saveFile } from "@tauri-apps/plugin-dialog";
import { api, type ConflictPolicy, type ImportReport } from "../../../api";
import { useAccounts } from "../../../data";
import { fmtNum, t } from "../../../i18n";
import { announce } from "../../../ui/a11y";
import { Button } from "../../../ui/Button";
import { Segmented } from "../../../ui/controls";
import { Dialog, DialogSteps } from "../../../ui/Dialog";
import { Num } from "../../../ui/motion";
import { PasswordDialog, PasswordForm } from "../../vault/PasswordDialog";
import { useOpenCount } from "../../vault/useOpenCount";
import { useRow } from "../kit/rowError";
import { SettingRow } from "../kit/SettingRow";

const backupFilter = () => [{ name: t("settings.backupFilter"), extensions: ["roalt"] }];

const COUNTS = [
  ["added", "settings.importAdded"],
  ["updated", "settings.importUpdated"],
  ["skipped", "settings.importSkipped"],
  ["failed", "settings.importFailed"],
] as const;

function ImportResult({ report, onDone }: { report: ImportReport; onDone: () => void }) {
  const [arrived, setArrived] = useState(false);
  useEffect(() => {
    setArrived(true);
    announce(COUNTS.map(([k, label]) => `${fmtNum(report[k])} ${t(label)}`).join(", "));
  }, [report]);
  return (
    <div className="dlg-body flex flex-col gap-5">
      <dl className="well set-report">
        {COUNTS.map(([k, label]) => (
          <div key={k}>
            <dt className="meta">{t(label)}</dt>
            <dd
              className="set-count"
              style={k === "failed" && report.failed ? { color: "var(--attention)" } : undefined}
            >
              <Num value={arrived ? report[k] : 0} format={(n) => fmtNum(Math.round(n))} />
            </dd>
          </div>
        ))}
      </dl>
      {report.settings != null && (
        <p className={report.settings ? "text-fg-2" : "alert"}>
          {t(report.settings ? "settings.importSettingsDone" : "settings.importSettingsFailed")}
        </p>
      )}
      <div className="flex justify-end">
        <Button variant="primary" onClick={onDone} data-autofocus>
          {t("common.done")}
        </Button>
      </div>
    </div>
  );
}

function ImportFlow({ path, onClose }: { path: string | null; onClose: () => void }) {
  const qc = useQueryClient();
  const [policy, setPolicy] = useState<ConflictPolicy>("skip");
  const empty = useAccounts().data?.length === 0;
  const [withSettings, setWithSettings] = useState<boolean | null>(null);
  const settings = withSettings ?? empty;
  const [report, setReport] = useState<ImportReport | null>(null);
  const [busy, setBusy] = useState(false);
  const got = useRef<ImportReport | null>(null);
  const close = () => !busy && onClose();
  return (
    <Dialog open={!!path} onClose={close} title={t("settings.importTitle")}>
      {path && (
        <DialogSteps step={report ? "report" : "form"}>
          {report ? (
            <ImportResult report={report} onDone={onClose} />
          ) : (
            <PasswordForm
              text={
                <div className="flex flex-col gap-4">
                  <p className="well mono text-[13px] break-all px-3 py-2.5 selectable">{path.split(/[\\/]/).pop()}</p>
                  <div className="flex flex-col gap-1.5">
                    <span className="label text-fg">{t("settings.importExisting")}</span>
                    <Segmented
                      label={t("settings.importExisting")}
                      value={policy}
                      options={[
                        { value: "skip", label: t("settings.importKeep") },
                        { value: "replace", label: t("settings.importReplace") },
                      ]}
                      onChange={setPolicy}
                    />
                  </div>
                  <label className="flex items-start gap-2.5">
                    <input
                      type="checkbox"
                      className="cb mt-0.5"
                      checked={settings}
                      onChange={(e) => setWithSettings(e.target.checked)}
                    />
                    <span className="flex flex-col min-w-0">
                      <span className="font-medium">{t("settings.importSettings")}</span>
                      <span className="text-[13px] text-fg-2">{t("settings.importSettingsHint")}</span>
                    </span>
                  </label>
                </div>
              }
              submitLabel={t("settings.import")}
              current
              currentLabel={t("settings.backupPassword")}
              wrongText={t("settings.importWrongPassword")}
              onSubmit={async ({ current }) => {
                got.current = await api.backupImport(path, current, policy, settings);
                if (got.current.settings) void qc.invalidateQueries();
              }}
              onDone={() => setReport(got.current)}
              onCancel={close}
              onBusy={setBusy}
            />
          )}
        </DialogSteps>
      )}
    </Dialog>
  );
}

function ImportDialog({ path, onClose }: { path: string | null; onClose: () => void }) {
  const opened = useOpenCount(!!path);
  return <ImportFlow key={opened} path={path} onClose={onClose} />;
}

function BackupActions() {
  const row = useRow();
  const master = row.ctx.vault.mode === "master";
  const [importing, setImporting] = useState<string | null>(null);
  const [exporting, setExporting] = useState(false);
  async function pick() {
    const path = await openFile({ multiple: false, directory: false, filters: backupFilter() }).catch(row.fail);
    if (path) setImporting(path);
  }
  return (
    <>
      <Button size="md" icon="upload" onClick={() => void pick()}>
        {t("settings.importEllipsis")}
      </Button>
      <Button size="md" icon="download" onClick={() => setExporting(true)}>
        {t("settings.exportEllipsis")}
      </Button>
      <ImportDialog path={importing} onClose={() => setImporting(null)} />
      <PasswordDialog
        open={exporting}
        onClose={() => setExporting(false)}
        title={t("settings.exportTitle")}
        text={t("settings.exportText")}
        submitLabel={t("settings.exportSubmit")}
        current={master}
        currentLabel={t("settings.masterPassword")}
        next
        nextLabel={t("settings.backupPassword")}
        minLength={12}
        onSubmit={async ({ current, next }) => {
          const date = new Date().toISOString().slice(0, 10);
          const path = await saveFile({ defaultPath: `RoALT-backup-${date}.roalt`, filters: backupFilter() });
          if (!path) throw { kind: "cancelled", message: "" };
          row.setResult(
            t("settings.exported", { count: await api.backupExport(path, next, master ? current : undefined) }),
          );
        }}
      />
    </>
  );
}

export function BackupRow() {
  return (
    <SettingRow id="backup">
      <BackupActions />
    </SettingRow>
  );
}
