import { useQuery } from "@tanstack/react-query";
import { api, type AccountSummary, type LaunchTarget, type PlayedServer } from "../../api";
import { useGame } from "../../data";
import { t } from "../../i18n";
import { Button } from "../../ui/Button";
import { Dialog } from "../../ui/Dialog";
import { Icon } from "../../ui/Icon";
import { accountName, ago } from "../accounts/shared";
import { ListFailed, ListLoading } from "./listStates";
import "./launch.css";

export function LastPlayedDialog({
  open,
  onClose,
  accounts,
  onPick,
}: {
  open: boolean;
  onClose: () => void;
  accounts: AccountSummary[];
  onPick: (target: LaunchTarget) => void;
}) {
  const list = useQuery({
    queryKey: ["serverHistory", "recent"],
    queryFn: api.serverRecent,
    enabled: open,
    staleTime: 0,
  });
  const ready = !!list.data && !list.isFetching;
  return (
    <Dialog open={open} onClose={onClose} title={t("launch.last.title")} width={520}>
      <div className="scroll max-h-[min(420px,60vh)] px-[22px] pb-2">
        {list.isError ? (
          <ListFailed list={list} />
        ) : !ready ? (
          <ListLoading radius={6} />
        ) : list.data.length === 0 ? (
          <p className="py-4 text-fg-2">{t("launch.last.none")}</p>
        ) : (
          <ul className="flex flex-col">
            {list.data.map((s) => (
              <Row key={`${s.placeId}-${s.jobId}`} s={s} accounts={accounts} onPick={onPick} />
            ))}
          </ul>
        )}
      </div>
      <p className="meta px-[22px] py-3 border-t border-line text-pretty">{t("launch.last.footer")}</p>
    </Dialog>
  );
}

function Row({
  s,
  accounts,
  onPick,
}: {
  s: PlayedServer;
  accounts: AccountSummary[];
  onPick: (target: LaunchTarget) => void;
}) {
  const g = useGame(s.placeId).data;
  const who = accounts.filter((a) => s.accountIds.includes(a.id)).map(accountName);
  return (
    <li className="flex flex-wrap items-center gap-x-3 gap-y-1.5 min-h-[52px] py-1.5">
      {g?.iconUrl ? (
        <img src={g.iconUrl} alt="" width={28} height={28} className="fav-icon" loading="lazy" />
      ) : (
        <span aria-hidden="true" className="grid place-content-center w-7 h-7 flex-none text-fg-3">
          <Icon name="clock" size={18} />
        </span>
      )}
      <span className="flex flex-col min-w-0 flex-[1_1_160px] leading-tight">
        <span className="font-semibold truncate">{g?.name ?? t("dashboard.place", { id: s.placeId })}</span>
        <span className="text-xs text-fg-3 truncate">
          {[ago(s.joinedAt), ...who.slice(0, 2), who.length > 2 ? `+${who.length - 2}` : ""]
            .filter(Boolean)
            .join(" · ")}
        </span>
      </span>
      <span className="flex flex-none items-center gap-1.5">
        {s.private ? (
          <span className="text-[12px] text-fg-3">{t("accounts.history.private")}</span>
        ) : (
          <Button size="sm" onClick={() => onPick({ kind: "server", placeId: s.placeId, jobId: s.jobId })}>
            {t("launch.last.thisServer")}
          </Button>
        )}
        <Button
          size="sm"
          variant="ghost"
          onClick={() => onPick({ kind: "place", placeId: s.placeId, launchData: null })}
        >
          {t("launch.last.thisGame")}
        </Button>
      </span>
    </li>
  );
}
