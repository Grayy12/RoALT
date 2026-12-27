import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { open as openFile } from "@tauri-apps/plugin-dialog";
import { api } from "../../../api";
import type { AutoBackupStatus } from "../../../bindings/AutoBackupStatus";
import { qk, useSettings } from "../../../data";
import { fmtDate, fmtSize, t } from "../../../i18n";
import { Button } from "../../../ui/Button";
import { NumberField, Segmented } from "../../../ui/controls";
import { ConfirmDialog } from "../../../ui/Dialog";
import { PasswordDialog } from "../../vault/PasswordDialog";
import { useOpenCount } from "../../vault/useOpenCount";
import { ActionButton } from "../kit/ActionButton";
import { useRow } from "../kit/rowError";
import { SettingRow } from "../kit/SettingRow";

const backupTime = (at: number) => fmtDate(at, { day: "numeric", month: "short", hour: "2-digit", minute: "2-digit" });

function AutoBackupSetupFlow({
  open,
  onClose,
  onSaved,
}: {
  open: boolean;
  onClose: () => void;
  onSaved: (s: AutoBackupStatus) => void;
}) {
  const row = useRow();
  const cfg = row.ctx.s.autoBackup;
  const master = row.ctx.vault.mode === "master";
  const [folder, setFolder] = useState(cfg.folder);
  const [every, setEvery] = useState(cfg.everyDays || 1);
  const [keep, setKeep] = useState(cfg.keep);
  async function pick() {
    const path = await openFile({ directory: true, multiple: false, title: t("settings.autoBackupPickTitle") }).catch(
      row.fail,
    );
    if (path) setFolder(path);
  }
  return (
    <PasswordDialog
      open={open}
      onClose={onClose}
      title={t("settings.autoBackup")}
      text={
        <div className="flex flex-col gap-4">
          <p>{t("settings.autoBackupText")}</p>
          <div className="flex flex-col gap-1.5">
            <span className="label text-fg">{t("settings.autoBackupFolder")}</span>
            <div className="flex items-center gap-2">
              <p className="well mono text-[13px] break-all px-3 py-2.5 selectable flex-1 min-w-0">
                {folder || t("settings.autoBackupNoFolder")}
              </p>
              <Button size="md" onClick={() => void pick()}>
                {t("settings.autoBackupPick")}
              </Button>
            </div>
          </div>
          <div className="flex flex-wrap items-center gap-x-6 gap-y-3">
            <div className="flex flex-col gap-1.5">
              <span className="label text-fg">{t("settings.autoBackupEvery")}</span>
              <Segmented
                label={t("settings.autoBackupEvery")}
                value={every}
                options={[
                  { value: 1, label: t("settings.autoBackupDay") },
                  { value: 7, label: t("settings.autoBackupWeek") },
                ]}
                onChange={setEvery}
              />
            </div>
            <NumberField
              label={t("settings.autoBackupKeep")}
              unit={t("settings.autoBackupFiles")}
              short={t("settings.autoBackupFiles")}
              min={1}
              max={30}
              value={keep}
              onCommit={setKeep}
            />
          </div>
        </div>
      }
      submitLabel={t("settings.autoBackupSave")}
      current={master}
      currentLabel={t("settings.masterPassword")}
      next
      nextLabel={t("settings.backupPassword")}
      minLength={12}
      onSubmit={async ({ current, next }) => {
        if (!folder) throw { kind: "invalid", message: t("settings.autoBackupNoFolder") };
        onSaved(await api.autoBackupSet(folder, every, keep, next, master ? current : undefined));
      }}
    />
  );
}

function AutoBackupSetup(props: { open: boolean; onClose: () => void; onSaved: (s: AutoBackupStatus) => void }) {
  const opened = useOpenCount(props.open);
  return <AutoBackupSetupFlow key={opened} {...props} />;
}

function AutoBackupActions() {
  const row = useRow();
  const qc = useQueryClient();
  const on = row.ctx.s.autoBackup.everyDays > 0;
  const [setup, setSetup] = useState(false);
  const [off, setOff] = useState(false);
  const [busy, setBusy] = useState<"now" | "test" | "off" | null>(null);
  const saved = (st: AutoBackupStatus) => {
    qc.setQueryData(qk.autoBackup, st);
    void qc.invalidateQueries({ queryKey: qk.settings });
    row.setError(null);
    row.setResult(st.last && !st.last.error ? t("settings.autoBackupDone") : null);
  };
  const act = (what: "now" | "test" | "off", run: () => Promise<void>) => {
    setBusy(what);
    row.setError(null);
    row.setResult(null);
    run()
      .catch(row.fail)
      .finally(() => setBusy(null));
  };
  return (
    <>
      {on && (
        <>
          <ActionButton
            busy={busy === "now"}
            label={t("settings.autoBackupNow")}
            busyLabel={t("settings.autoBackupNowBusy")}
            onRun={() => act("now", () => api.autoBackupRun().then(saved))}
          />
          <ActionButton
            busy={busy === "test"}
            label={t("settings.autoBackupTest")}
            busyLabel={t("settings.autoBackupTesting")}
            onRun={() =>
              act("test", () =>
                api.autoBackupTest().then((c) => row.setResult(t("settings.autoBackupOpens", { ...c }))),
              )
            }
          />
        </>
      )}
      <Button size="md" onClick={() => setSetup(true)}>
        {t(on ? "settings.autoBackupChange" : "settings.autoBackupSetUp")}
      </Button>
      {on && (
        <Button size="md" onClick={() => setOff(true)}>
          {t("settings.autoBackupOff")}
        </Button>
      )}
      <AutoBackupSetup open={setup} onClose={() => setSetup(false)} onSaved={saved} />
      <ConfirmDialog
        open={off}
        onClose={() => busy !== "off" && setOff(false)}
        onConfirm={() =>
          act("off", () =>
            api.autoBackupSet("", 0, 5).then((st) => {
              saved(st);
              setOff(false);
            }),
          )
        }
        busy={busy === "off"}
        title={t("settings.autoBackupOffTitle")}
        text={t("settings.autoBackupOffText")}
        confirmLabel={t("settings.autoBackupOff")}
      />
    </>
  );
}

export function AutoBackupRow() {
  const cfg = useSettings().data!.autoBackup;
  const st = useQuery({ queryKey: qk.autoBackup, queryFn: api.autoBackupStatus }).data;
  const last = st?.last;
  const detail = cfg.everyDays > 0 && (
    <>
      <span className="block truncate text-fg-2" title={cfg.folder}>
        {[
          t(cfg.everyDays === 1 ? "settings.autoBackupDaily" : "settings.autoBackupWeekly", { folder: cfg.folder }),
          last && !last.error && t("settings.autoBackupLast", { when: backupTime(last.at), size: fmtSize(last.bytes) }),
          st && t("settings.autoBackupKept", { kept: st.kept }),
        ]
          .filter(Boolean)
          .join(" · ")}
      </span>
      {last?.error && (
        <span className="alert block">
          {t("settings.autoBackupFailed", { when: backupTime(last.at), why: last.error })}
        </span>
      )}
    </>
  );
  return (
    <SettingRow id="autoBackup" detail={detail || undefined}>
      <AutoBackupActions />
    </SettingRow>
  );
}
