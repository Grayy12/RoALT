import { openUrl } from "@tauri-apps/plugin-opener";
import type { Presence } from "../../../api";
import { t } from "../../../i18n";
import { Button } from "../../../ui/Button";
import { copyText, toastError } from "../../../ui/Toast";
import { PresenceStatus } from "../shared";

const openLink = (url: string) => openUrl(url).catch(toastError);

export function PresenceBlock({ p }: { p: Presence | null }) {
  if (!p) return <span className="text-fg-3">{t("accounts.detail.noAnswer")}</span>;
  if (p.kind !== "inGame") return <PresenceStatus presence={p} />;
  const job = p.gameId;
  const place = p.placeId;
  return (
    <div className="flex flex-col gap-2 min-w-0">
      <PresenceStatus presence={p} />
      {place !== null && (
        <span className="mono text-xs text-fg-3 truncate selectable">
          {job
            ? t("accounts.detail.placeJob", { place, job: `${job.slice(0, 8)}…${job.slice(-4)}` })
            : t("accounts.detail.place", { place })}
        </span>
      )}
      {(place !== null || job) && (
        <div className="flex flex-wrap gap-2">
          {place !== null && (
            <Button size="md" iconEnd="external" onClick={() => openLink(`https://www.roblox.com/games/${place}`)}>
              {t("accounts.detail.openGame")}
            </Button>
          )}
          {job && (
            <Button size="md" icon="copy" onClick={() => copyText(job, t("accounts.detail.jobIdCopied"))}>
              {t("accounts.detail.copyJobId")}
            </Button>
          )}
        </div>
      )}
    </div>
  );
}
