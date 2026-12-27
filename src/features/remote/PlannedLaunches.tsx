import { useQueryClient } from "@tanstack/react-query";
import { api, type RemoteSchedule } from "../../api";
import { qk } from "../../data";
import { fmtDate, t } from "../../i18n";
import { Button } from "../../ui/Button";
import { toastError } from "../../ui/Toast";

export function PlannedLaunches({ planned }: { planned: RemoteSchedule[] }) {
  const qc = useQueryClient();
  if (planned.length === 0) return null;
  const cancel = async (id: number) => {
    try {
      await api.remoteScheduleCancel(id);
    } catch (e) {
      toastError(e);
    }
    await qc.invalidateQueries({ queryKey: qk.remote });
  };
  return (
    <div className="remote-devices">
      <div style={{ fontSize: 13, fontWeight: 600, color: "var(--fg)" }}>{t("remote.planned.title")}</div>
      {planned.map((p) => (
        <div key={p.id} className="remote-device">
          <div className="remote-device-meta">
            <div className="remote-device-name">
              {p.favourite ? `★ ${p.favourite}` : t("servers.nAccounts", { count: p.accounts.length })}
            </div>
            <div className="remote-device-sub">
              {t("remote.planned.by", {
                when: fmtDate(p.at, {
                  weekday: "short",
                  day: "numeric",
                  month: "short",
                  hour: "numeric",
                  minute: "2-digit",
                }),
                device: p.device,
              })}
            </div>
          </div>
          <div className="remote-device-actions">
            <Button size="sm" onClick={() => void cancel(p.id)}>
              {t("remote.planned.cancel")}
            </Button>
          </div>
        </div>
      ))}
    </div>
  );
}
