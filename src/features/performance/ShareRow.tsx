import { useRef, useState } from "react";
import { open as openFile, save as saveFile } from "@tauri-apps/plugin-dialog";
import { writeText } from "@tauri-apps/plugin-clipboard-manager";
import { api, asError, type Profile } from "../../api";
import { t } from "../../i18n";
import { Button } from "../../ui/Button";
import { Collapse } from "../../ui/motion";
import { PasteCodeDialog } from "../../ui/PasteCodeDialog";
import { fromCode as readCode, toCode as shareCode } from "../../ui/shareCode";
import { friendly } from "../../ui/Toast";
import { storedFps } from "../dashboard/previewFps";
import { useJumpTarget } from "../settings/jump";
import { errorText } from "../settings/kit/rowError";
import { SettingSection } from "../settings/kit/SettingSection";

const profileFilter = () => [{ name: t("performance.profileFilter"), extensions: ["json"] }];
const CODE = "RoALT-PERF:";
const toCode = (json: string) => shareCode(CODE, json);
const fromCode = (code: string) => readCode(CODE, code);

export function ShareRow({ onProfile, block }: { onProfile: (p: Profile) => void; block?: string }) {
  const ref = useRef<HTMLDivElement>(null);
  useJumpTarget("share", ref);
  const [pasteOpen, setPasteOpen] = useState(false);
  const [note, setNote] = useState<{ text: string; failed?: boolean } | null>(null);

  const act = (job: () => Promise<string | void>) => {
    setNote(null);
    job().then(
      (done) => done && setNote({ text: done }),
      (e) => {
        const text = errorText(e);
        if (text) setNote({ text, failed: true });
      },
    );
  };

  const copyCode = () =>
    act(async () => {
      await writeText(toCode(await api.performanceProfile(storedFps())));
      return t("performance.codeCopied");
    });
  const exportFile = () =>
    act(async () => {
      const path = await saveFile({
        defaultPath: `RoALT-performance-${new Date().toISOString().slice(0, 10)}.json`,
        filters: profileFilter(),
      });
      if (!path) return;
      await api.performanceExport(path, storedFps());
      return t("performance.exported");
    });
  const importFile = () =>
    act(async () => {
      const path = await openFile({ multiple: false, directory: false, filters: profileFilter() });
      if (path) onProfile(await api.performanceRead(path));
    });

  return (
    <SettingSection sub label="performance.shareTitle" block={block}>
      <div ref={ref} className="set-row">
        <div className="set-line">
          <p className="set-text set-hint">{t("performance.shareHint")}</p>
          <div className="set-control">
            <Button size="md" onClick={copyCode}>
              {t("performance.copyCode")}
            </Button>
            <Button size="md" aria-haspopup="dialog" onClick={() => setPasteOpen(true)}>
              {t("performance.pasteCode")}
            </Button>
            <Button size="md" variant="ghost" onClick={exportFile}>
              {t("performance.export")}
            </Button>
            <Button size="md" variant="ghost" onClick={importFile}>
              {t("performance.import")}
            </Button>
          </div>
        </div>
        <div role="status">
          <Collapse open={!!note && !note.failed}>
            <p className="set-result">{note?.text}</p>
          </Collapse>
        </div>
        <Collapse open={!!note?.failed}>
          <p role="alert" className="alert set-error">
            {note?.text}
          </p>
        </Collapse>
      </div>
      <PasteDialog
        open={pasteOpen}
        onClose={() => setPasteOpen(false)}
        onProfile={(p) => {
          setPasteOpen(false);
          onProfile(p);
        }}
      />
    </SettingSection>
  );
}

function PasteDialog({
  open,
  onClose,
  onProfile,
}: {
  open: boolean;
  onClose: () => void;
  onProfile: (p: Profile) => void;
}) {
  const use = async (code: string) => {
    const json = fromCode(code);
    if (json === null) return t("performance.badCode");
    try {
      onProfile(await api.performanceParse(json));
      return null;
    } catch (e) {
      return friendly(asError(e));
    }
  };
  return (
    <PasteCodeDialog
      open={open}
      onClose={onClose}
      title={t("performance.pasteTitle")}
      label={t("performance.pasteLabel")}
      submit={t("performance.review")}
      prefix={CODE}
      use={use}
    />
  );
}
