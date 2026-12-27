import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { open as openFile, save as saveFile } from "@tauri-apps/plugin-dialog";
import { api, asError } from "../../../api";
import type { ConfigDiff } from "../../../bindings/ConfigDiff";
import { qk, useAccounts } from "../../../data";
import { t } from "../../../i18n";
import { Button } from "../../../ui/Button";
import { Dialog } from "../../../ui/Dialog";
import { friendly } from "../../../ui/Toast";
import { useOpenCount } from "../../vault/useOpenCount";
import { useRow } from "../kit/rowError";
import { SettingRow } from "../kit/SettingRow";
import { ENTRIES, entry, type Field } from "../registry";

const configFilter = () => [{ name: t("settings.configFilter"), extensions: ["json"] }];

const fieldsOf = (f?: Field | readonly Field[]): readonly string[] =>
  f === undefined ? [] : typeof f === "string" ? [f] : f;

function settingLabel(key: string) {
  const own = ENTRIES.find((x) => fieldsOf(x.field).includes(key));
  const inner = ENTRIES.find((x) => fieldsOf(x.field).some((f) => f.startsWith(`${key}.`)));
  const e = own ?? (inner?.parent ? entry(inner.parent) : inner);
  return e ? t(e.label) : key;
}

type Preview = { path: string; diff: ConfigDiff };

function ConfigImportFlow({ preview, onClose }: { preview: Preview | null; onClose: () => void }) {
  const row = useRow();
  const qc = useQueryClient();
  const empty = useAccounts().data?.length === 0;
  const [withSettings, setWithSettings] = useState<boolean | null>(null);
  const settings = withSettings ?? empty;
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const d = preview?.diff;
  const lists = d
    ? (
        [
          ["settings.configNewGroups", d.newGroups],
          ["settings.configNewFavourites", d.newFavourites],
          ["settings.configSkipped", d.skippedFavourites],
          ["settings.configSettings", d.settingsChanged.map(settingLabel)],
        ] as const
      ).filter(([, items]) => items.length > 0)
    : [];
  const changes = !!d && d.newGroups.length + d.newFavourites.length + (settings ? d.settingsChanged.length : 0) > 0;
  const close = () => !busy && onClose();
  async function apply() {
    if (!preview || busy || !changes) return;
    setBusy(true);
    setError(null);
    try {
      const r = await api.configImport(preview.path, settings && preview.diff.settingsChanged.length > 0);
      void qc.invalidateQueries(r.settings ? undefined : { queryKey: qk.favourites });
      row.setError(r.settings === false ? t("settings.configSettingsFailed") : null);
      row.setResult(t("settings.configImported", { groups: preview.diff.newGroups.length, favourites: r.added }));
      onClose();
    } catch (e) {
      setError(friendly(asError(e)));
    } finally {
      setBusy(false);
    }
  }
  return (
    <Dialog open={!!preview} onClose={close} title={t("settings.configImportTitle")}>
      <div className="dlg-body flex flex-col gap-4">
        {lists.length === 0 && <p className="text-fg-2">{t("settings.configNothing")}</p>}
        {lists.map(([label, items]) => (
          <div key={label} className="flex flex-col gap-1">
            <span className="label text-fg">{t(label)}</span>
            <p className="text-fg-2 break-words selectable">{items.join(", ")}</p>
          </div>
        ))}
        {!!d?.settingsChanged.length && (
          <label className="flex items-start gap-2.5">
            <input
              type="checkbox"
              className="cb mt-0.5"
              checked={settings}
              onChange={(e) => setWithSettings(e.target.checked)}
            />
            <span className="font-medium">{t("settings.configAlso")}</span>
          </label>
        )}
        {error && (
          <p role="alert" className="alert">
            {error}
          </p>
        )}
      </div>
      <div className="dlg-foot">
        <Button onClick={close} disabled={busy}>
          {t("common.cancel")}
        </Button>
        <Button
          variant="primary"
          busy={busy}
          aria-disabled={!changes || undefined}
          onClick={() => void apply()}
          data-autofocus
        >
          {t("settings.configApply")}
        </Button>
      </div>
    </Dialog>
  );
}

function ConfigImport(props: { preview: Preview | null; onClose: () => void }) {
  const opened = useOpenCount(!!props.preview);
  return <ConfigImportFlow key={opened} {...props} />;
}

function ConfigActions() {
  const row = useRow();
  const [preview, setPreview] = useState<Preview | null>(null);
  const [busy, setBusy] = useState(false);
  async function pick() {
    row.setError(null);
    row.setResult(null);
    try {
      const path = await openFile({ multiple: false, directory: false, filters: configFilter() });
      if (path) setPreview({ path, diff: await api.configPreview(path) });
    } catch (e) {
      row.fail(e);
    }
  }
  async function exportFile() {
    row.setError(null);
    row.setResult(null);
    const date = new Date().toISOString().slice(0, 10);
    const path = await saveFile({ defaultPath: `RoALT-settings-${date}.json`, filters: configFilter() }).catch(
      row.fail,
    );
    if (!path) return;
    setBusy(true);
    try {
      const c = await api.configExport(path);
      row.setResult(
        [
          t("settings.configExported", { groups: c.groups, favourites: c.favourites }),
          c.leftOut > 0 && t("settings.configLeftOut", { count: c.leftOut }),
        ]
          .filter(Boolean)
          .join(" "),
      );
    } catch (e) {
      row.fail(e);
    } finally {
      setBusy(false);
    }
  }
  return (
    <>
      <Button size="md" icon="upload" onClick={() => void pick()}>
        {t("settings.importEllipsis")}
      </Button>
      <Button size="md" icon="download" busy={busy} onClick={() => !busy && void exportFile()}>
        {t("settings.exportEllipsis")}
      </Button>
      <ConfigImport preview={preview} onClose={() => setPreview(null)} />
    </>
  );
}

export function ConfigRow() {
  return (
    <SettingRow id="config">
      <ConfigActions />
    </SettingRow>
  );
}
