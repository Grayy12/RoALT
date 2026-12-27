import { useEffect, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { openUrl } from "@tauri-apps/plugin-opener";
import { api, asError, events, type InstallProgress, type RobloxClient } from "../../../api";
import { qk } from "../../../data";
import { t } from "../../../i18n";
import { Skeleton } from "../../../ui/Bits";
import { Button } from "../../../ui/Button";
import { Meter } from "../../../ui/Meter";
import { Morph, Swap } from "../../../ui/motion";
import { StatusPill, type Tone } from "../../../ui/Status";
import { friendly } from "../../../ui/Toast";
import { useRow } from "../kit/rowError";
import { SettingRow } from "../kit/SettingRow";

const ROBLOX_DOWNLOAD = "https://www.roblox.com/download";

function pill(c: RobloxClient): [Tone, string] {
  if (!c.path) return ["attention", t("settings.clientNotInstalled")];
  if (c.bootstrapper)
    return [
      "info",
      c.bootstrapperName ? t("settings.clientVia", { name: c.bootstrapperName }) : t("settings.clientBootstrapper"),
    ];
  return c.outdated ? ["attention", t("settings.clientOutdatedBadge")] : ["ok", t("settings.clientDetected")];
}

function version(c: RobloxClient) {
  if (!c.path || c.bootstrapper) return null;
  if (c.outdated && c.latest)
    return t("settings.clientOutdated", { version: c.version ?? t("settings.versionUnknown"), latest: c.latest });
  return c.latest && c.version === c.latest
    ? t("settings.clientLatest", { version: c.version })
    : (c.version ?? t("settings.versionUnknown"));
}

function installStep(p: InstallProgress | null) {
  switch (p?.stage) {
    case "downloading":
      return t("settings.installDownloading", { percent: p.percent });
    case "verifying":
      return t("settings.installVerifying");
    case "installing":
      return t("settings.installRunning");
    default:
      return null;
  }
}

function Install({ client }: { client: RobloxClient }) {
  const row = useRow();
  const qc = useQueryClient();
  const [progress, setProgress] = useState<InstallProgress | null>(null);
  const [failed, setFailed] = useState(false);
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    const un = events.onRobloxInstall(setProgress);
    return () => void un.then((f) => f());
  }, []);
  const step = installStep(progress);

  async function install() {
    setBusy(true);
    setFailed(false);
    row.setError(null);
    row.setResult(null);
    try {
      const c = await api.robloxInstall();
      qc.setQueryData(qk.client, c);
      row.setResult(
        c.version ? t("settings.robloxInstalledVersion", { version: c.version }) : t("settings.robloxInstalled"),
      );
    } catch (e) {
      setFailed(true);
      row.fail(e);
    } finally {
      setBusy(false);
      row.refocus();
    }
  }

  return (
    <Morph innerClassName="gap-2">
      <Swap k={step ? "busy" : "idle"}>
        {step ? (
          <span role="status" className="flex items-center gap-3 text-[13px] text-fg-2">
            {progress?.stage === "downloading" ? (
              <Meter value={progress.percent} label={t("settings.installDownloadingStage")} className="w-28" />
            ) : (
              <span aria-hidden="true" className="live-bar w-28" />
            )}
            <span aria-hidden="true">{step}</span>
            <span className="sr-only">
              {progress?.stage === "downloading" ? t("settings.installDownloadingStage") : step}
            </span>
          </span>
        ) : (
          <>
            {failed && (
              <Button
                size="md"
                variant="ghost"
                iconEnd="external"
                onClick={() => openUrl(ROBLOX_DOWNLOAD).catch(row.fail)}
              >
                roblox.com/download
              </Button>
            )}
            <Button
              size="md"
              variant={client.path ? "secondary" : "primary"}
              disabled={busy}
              aria-describedby={row.describedBy}
              onClick={() => void install()}
            >
              {!client.path
                ? t("settings.installRoblox")
                : client.outdated
                  ? t("settings.updateRoblox")
                  : t("settings.reinstallRoblox")}
            </Button>
          </>
        )}
      </Swap>
    </Morph>
  );
}

export function ClientCard() {
  const client = useQuery({ queryKey: qk.client, queryFn: api.robloxClient, staleTime: 0 });
  const c = client.data;
  const [tone, word] = c ? pill(c) : (["neutral", ""] as const);
  const v = c && version(c);
  return (
    <SettingRow
      id="client"
      title={
        c ? (
          <Swap k={word}>
            <StatusPill tone={tone} label={word} />
          </Swap>
        ) : client.isError ? undefined : (
          <Skeleton width={112} height={22} radius={999} />
        )
      }
      detail={
        client.isError ? (
          <span className="alert">{friendly(asError(client.error))}</span>
        ) : c?.path ? (
          <>
            {v && <span className="mono block truncate text-fg-2">{v}</span>}
            <span className="mono block truncate selectable" title={c.path}>
              {c.path}
            </span>
          </>
        ) : (
          c && t("settings.robloxMissing")
        )
      }
    >
      {client.isError ? (
        <Button size="md" onClick={() => void client.refetch()}>
          {t("common.tryAgain")}
        </Button>
      ) : (
        c && !c.bootstrapper && <Install client={c} />
      )}
    </SettingRow>
  );
}
