import { useId, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { api, type AccountSummary, type ServerVisit } from "../../../api";
import { qk, useBulk, useInstances, useMultiStatus } from "../../../data";
import { t } from "../../../i18n";
import { Skeleton } from "../../../ui/Bits";
import { Button } from "../../../ui/Button";
import { launchBlocked, launchOne, useLaunchStep } from "../../launch/launchQueue";
import { Section } from "../DetailSection";
import { ago } from "../shared";

export function RecentServers({ account: a, playing }: { account: AccountSummary; playing: boolean }) {
  const history = useQuery({
    queryKey: qk.serverHistory(a.id),
    queryFn: () => api.serverHistory(a.id),
    staleTime: 0,
    refetchInterval: 60_000,
  });
  const multi = useMultiStatus().data;
  const batch = useBulk().data;
  const others = (useInstances().data ?? []).some((i) => i.state !== "exited" && i.accountId !== a.id);
  const step = useLaunchStep();
  const blocked = playing ? t("play.already") : (step ?? launchBlocked(others, multi, batch));
  const [joining, setJoining] = useState<string | null>(null);
  const reasonId = useId();

  if (history.isPending) {
    return (
      <Section label={t("accounts.history.title")}>
        {[0, 1].map((i) => (
          <span key={i} className="flex items-center justify-between gap-3" aria-hidden="true">
            <Skeleton width={i ? 110 : 150} height={14} />
            <Skeleton width={64} height={28} radius={999} />
          </span>
        ))}
      </Section>
    );
  }
  const list = history.data?.slice(0, 10) ?? [];
  if (!list.length) return null;

  const rejoin = (v: ServerVisit) => {
    setJoining(v.jobId);
    launchOne(a, { kind: "server", placeId: v.placeId, jobId: v.jobId }).finally(() => setJoining(null));
  };
  const stop = blocked !== null || joining !== null;
  return (
    <Section label={t("accounts.history.title")}>
      <ul className="flex flex-col gap-2.5">
        {list.map((v) => (
          <li key={`${v.jobId}-${v.joinedAt}`} className="flex items-center justify-between gap-3">
            <ServerName visit={v} />
            {v.private ? (
              <span className="flex-none text-[12px] text-fg-3">{t("accounts.history.private")}</span>
            ) : (
              <Button
                size="sm"
                busy={joining === v.jobId}
                aria-disabled={stop || undefined}
                aria-describedby={blocked ? reasonId : undefined}
                onClick={() => !stop && rejoin(v)}
              >
                {t("accounts.history.rejoin")}
              </Button>
            )}
          </li>
        ))}
      </ul>
      {blocked && (
        <p id={reasonId} className="meta">
          {blocked}
        </p>
      )}
    </Section>
  );
}

function ServerName({ visit: v }: { visit: ServerVisit }) {
  const game = useQuery({ queryKey: qk.game(v.placeId), queryFn: () => api.gameInfo(v.placeId) }).data;
  return (
    <span className="flex flex-col min-w-0">
      <span className="truncate">{game?.name ?? t("dashboard.place", { id: v.placeId })}</span>
      <span className="mono text-[12px] text-fg-3">{ago(v.joinedAt)}</span>
    </span>
  );
}
